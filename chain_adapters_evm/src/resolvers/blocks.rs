use alloy::{
    eips::{BlockId, BlockNumberOrTag},
    providers::Provider,
    rpc::{client::BatchRequest, types::Block},
};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::types::BlockNumberAndTimestamp;
use moka::future::Cache;
use std::{num::NonZeroU32, sync::Arc, time::Duration};

use crate::types::contracts::RpcProvider;

const AVERAGE_BLOCK_TIME_MILLIS_RANGE: u64 = 100;

pub struct BlocksResolver {
    chain_id: i32,
    rate_limiter: DefaultDirectRateLimiter,
    rpc_provider: Arc<RpcProvider>,
    safe_block_offset: u64,
    max_batch_call_size: u64,
    block_at_timestamp_cache: Cache<NaiveDateTime, BlockNumberAndTimestamp>,
}

impl BlocksResolver {
    pub fn new(
        chain_id: i32,
        rpc_provider: Arc<RpcProvider>,
        max_rps: u32,
        safe_block_offset: u64,
        max_batch_call_size: u64,
    ) -> Self {
        Self {
            chain_id,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
            rpc_provider,
            safe_block_offset,
            max_batch_call_size,
            // cache lasts 1 hour here
            block_at_timestamp_cache: Cache::builder()
                .time_to_live(Duration::from_secs(60 * 60))
                .build(),
        }
    }

    pub async fn resolve_latest_safe(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        let raw_block = self.fetch_latest_safe_raw_block().await?;

        let number = raw_block.header.number as i64;
        let timestamp = DateTime::from_timestamp(raw_block.header.timestamp as i64, 0)
            .with_context(|| format!("Could not convert timestamp {}", raw_block.header.timestamp))?
            .naive_utc();

        Ok(BlockNumberAndTimestamp { number, timestamp })
    }

    pub async fn resolve_at_timestamp(
        &self,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<BlockNumberAndTimestamp> {
        if let Some(block) = self.block_at_timestamp_cache.get(&timestamp).await {
            return Ok(block);
        }

        let (latest_safe_block, mut average_block_time_millis) = self
            .fetch_latest_safe_block_and_calculate_average_block_time_millis()
            .await?;

        let mut reference_block = latest_safe_block.clone();
        let timestamp_unix = timestamp.and_utc().timestamp() as u64;

        loop {
            let delta_millis =
                (timestamp_unix as f64 - reference_block.header.timestamp as f64) * 1000.0;

            let predicted_block_number = reference_block.header.number as f64
                + (delta_millis / average_block_time_millis as f64).round();
            let predicted_block_number = predicted_block_number as u64;

            let range_lower_bound = predicted_block_number - self.max_batch_call_size / 2;
            let range_upper_bound = (predicted_block_number + self.max_batch_call_size / 2)
                .min(latest_safe_block.header.number);

            let blocks = self
                .fetch_blocks_in_range(range_lower_bound, range_upper_bound)
                .await?;

            if blocks.is_empty() {
                anyhow::bail!(
                    "No blocks fetched in range {range_lower_bound} to {range_upper_bound}"
                );
            }

            let first_block_in_range_timestamp =
                blocks.first().map(|block| block.header.timestamp).unwrap();
            let last_block_in_range_timestamp =
                blocks.last().map(|block| block.header.timestamp).unwrap();

            if first_block_in_range_timestamp <= timestamp_unix
                && last_block_in_range_timestamp >= timestamp_unix
            {
                for block in blocks.iter().rev() {
                    if block.header.timestamp > timestamp_unix {
                        continue;
                    }

                    let block = BlockNumberAndTimestamp {
                        number: block.header.number as i64,
                        timestamp: DateTime::from_timestamp(block.header.timestamp as i64, 0)
                            .with_context(|| {
                                format!("Could not convert timestamp {}", block.header.timestamp)
                            })?
                            .naive_utc(),
                    };
                    self.block_at_timestamp_cache.insert(timestamp, block).await;
                    return Ok(block);
                }
            }

            let last_block = blocks.last().cloned().unwrap();
            average_block_time_millis =
                calculate_average_block_time_millis(&last_block, &reference_block);
            reference_block = last_block;
        }
    }

    async fn fetch_latest_safe_block_and_calculate_average_block_time_millis(
        &self,
    ) -> anyhow::Result<(Block, u64)> {
        self.rate_limiter.until_ready().await;
        let latest_fetched_raw_block = self
            .rpc_provider
            .get_block(BlockId::latest())
            .await
            .context("Could not fetch latest block")?
            .context("No error but no latest block fetched")?;

        let previous_block_number =
            latest_fetched_raw_block.header.number - AVERAGE_BLOCK_TIME_MILLIS_RANGE;

        self.rate_limiter.until_ready().await;
        let previous_block = self
            .rpc_provider
            .get_block_by_number(BlockNumberOrTag::Number(previous_block_number))
            .await
            .with_context(|| format!("Could not fetch block with number {previous_block_number}"))?
            .with_context(|| {
                format!(
                    "No block with number {} found in chain with id {}",
                    previous_block_number, self.chain_id
                )
            })?;

        let average_block_time_millis =
            calculate_average_block_time_millis(&previous_block, &latest_fetched_raw_block);

        Ok((latest_fetched_raw_block, average_block_time_millis))
    }

    async fn fetch_latest_safe_raw_block(&self) -> anyhow::Result<Block> {
        self.rate_limiter.until_ready().await;
        let latest_block = self
            .rpc_provider
            .get_block(BlockId::latest())
            .await
            .with_context(|| {
                format!(
                    "Could not fetch latest safe block from RPC on chain with id {}",
                    self.chain_id
                )
            })?
            .with_context(|| format!("No latest safe block for chain with id {}", self.chain_id))?;

        let latest_safe_block_number = latest_block.header.number - self.safe_block_offset;

        self.rate_limiter.until_ready().await;
        self.rpc_provider
            .get_block_by_number(BlockNumberOrTag::Number(latest_safe_block_number))
            .await
            .with_context(|| {
                format!(
                    "Could not fetch safe block {} from RPC on chain with id {}",
                    latest_safe_block_number, self.chain_id
                )
            })?
            .with_context(|| {
                format!(
                    "No latest safe block {} for chain with id {}",
                    latest_safe_block_number, self.chain_id
                )
            })
    }

    async fn fetch_blocks_in_range(
        &self,
        from_number: u64,
        to_number: u64,
    ) -> anyhow::Result<Vec<Block>> {
        if from_number >= to_number {
            anyhow::bail!("Invalid range: from ({from_number}) >= to ({to_number})");
        }

        let mut batch = BatchRequest::new(self.rpc_provider.client());
        let mut futures = FuturesUnordered::<_>::new();
        for i in from_number..to_number {
            futures.push(
                batch
                    .add_call("eth_getBlockByNumber", &(format!("0x{i:x}"), false))
                    .with_context(|| format!("Could not add block with number {i} to batch to compute block production rate"))?,
            );
        }

        self.rate_limiter.until_ready().await;
        batch
            .send()
            .await
            .context("Could not fetch latest blocks from RPC to compute block production rate")?;

        let mut blocks = Vec::with_capacity((to_number - from_number) as usize);
        while let Some(res) = futures.next().await {
            let block: Block = res.context(
                "Could not fetch block by number from RPC to compute block production rate",
            )?;
            blocks.push(block);
        }

        Ok(blocks)
    }
}

fn calculate_average_block_time_millis(block0: &Block, block1: &Block) -> u64 {
    let blocks_amount = block0.header.number.abs_diff(block1.header.number) as f64;
    let seconds_amount = block0.header.timestamp.abs_diff(block1.header.timestamp) as f64;
    ((seconds_amount / blocks_amount) * 1000.0).round() as u64
}

// Uncomment to run quick tests
// #[cfg(test)]
// mod test {
//     use std::time::Duration;

//     use crate::types::contracts::get_chain_http_provider;

//     use super::*;

//     #[tokio::test]
//     async fn test_fetch_block_at_mainnet() {
//         let rpc_provider = Arc::new(
//             get_chain_http_provider(1, "https://eth.llamarpc.com".parse().unwrap()).unwrap(),
//         );
//         let resolver = BlocksResolver::new(1, rpc_provider.clone(), 5, 10, 10);

//         let reference_raw_block = resolver.resolve_latest_safe().await.unwrap();
//         let reference_block = rpc_provider
//             .get_block_by_number(BlockNumberOrTag::Number(
//                 (reference_raw_block.number - 100) as u64,
//             ))
//             .await
//             .unwrap()
//             .unwrap();

//         let reference_block_timestamp =
//             DateTime::from_timestamp(reference_block.header.timestamp as i64, 0)
//                 .unwrap()
//                 .naive_utc();

//         let block = resolver
//             .resolve_at_timestamp(reference_block_timestamp)
//             .await
//             .unwrap();

//         assert_eq!(block.number, reference_block.header.number as i64);
//         assert_eq!(block.timestamp, reference_block_timestamp);

//         // in the following test we check that even if the timestamp is after the block's timestamp
//         // by a few second (as long as it doesn't cross over the next block's timestamp), the block
//         // is found too
//         let later_timestamp = reference_block_timestamp + Duration::from_secs(6);

//         let block = resolver
//             .resolve_at_timestamp(later_timestamp)
//             .await
//             .unwrap();

//         assert_eq!(block.number, reference_block.header.number as i64);
//         assert_eq!(block.timestamp, reference_block_timestamp);

//         // in the following test we check that a later timestamp that crosses over to the new block
//         // makes the algorithm pick that new block
//         let even_later_timestamp = reference_block_timestamp + Duration::from_secs(14);

//         let block = resolver
//             .resolve_at_timestamp(even_later_timestamp)
//             .await
//             .unwrap();

//         assert_eq!(block.number, (reference_block.header.number + 1) as i64);
//     }

//     #[tokio::test]
//     async fn test_fetch_block_at_taiko() {
//         let rpc_provider = Arc::new(
//             get_chain_http_provider(167000, "https://rpc.mainnet.taiko.xyz".parse().unwrap())
//                 .unwrap(),
//         );
//         let resolver = BlocksResolver::new(167000, rpc_provider.clone(), 5, 10, 15);

//         let block = resolver
//             .resolve_at_timestamp(DateTime::from_timestamp(1758287700, 0).unwrap().naive_utc())
//             .await
//             .unwrap();

//         assert_eq!(block.number, 2512390);
//     }

//     #[tokio::test]
//     async fn test_fetch_block_at_plasma() {
//         let rpc_provider = Arc::new(
//             get_chain_http_provider(9745, "https://rpc.plasma.to".parse().unwrap()).unwrap(),
//         );
//         let resolver = BlocksResolver::new(9745, rpc_provider.clone(), 5, 30, 5);

//         let block = resolver
//             .resolve_at_timestamp(DateTime::from_timestamp(1762876800, 0).unwrap().naive_utc())
//             .await
//             .unwrap();

//         assert_eq!(block.number, 5947221);
//     }
// }
