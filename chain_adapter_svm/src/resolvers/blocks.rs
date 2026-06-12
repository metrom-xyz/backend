use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::types::BlockNumberAndTimestamp;
use moka::future::Cache;
use solana_client::nonblocking::rpc_client::RpcClient;
use std::{num::NonZeroU32, sync::Arc, time::Duration};

const AVERAGE_SLOT_TIME_MILLIS_RANGE: u64 = 1000;
const BLOCKS_BATCH_SIZE: u64 = 20;
const BLOCK_AT_TIMESTAMP_MAX_ATTEMPTS: u32 = 15;

pub struct BlocksResolver {
    chain_id: i32,
    rate_limiter: DefaultDirectRateLimiter,
    rpc_client: Arc<RpcClient>,
    safe_slot_offset: u64,
    block_at_timestamp_cache: Cache<NaiveDateTime, BlockNumberAndTimestamp>,
}

impl BlocksResolver {
    pub fn new(
        chain_id: i32,
        rpc_client: Arc<RpcClient>,
        max_rps: u32,
        safe_slot_offset: u64,
    ) -> Self {
        Self {
            chain_id,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
            rpc_client,
            safe_slot_offset,
            // cache lasts 1 hour here
            block_at_timestamp_cache: Cache::builder()
                .time_to_live(Duration::from_secs(60 * 60))
                .build(),
        }
    }

    pub async fn resolve_latest_safe(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        self.fetch_latest_safe_block().await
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

        let mut reference_block = latest_safe_block;
        let timestamp_unix = timestamp.and_utc().timestamp();

        for _ in 0..BLOCK_AT_TIMESTAMP_MAX_ATTEMPTS {
            let delta_millis = (timestamp_unix as f64
                - reference_block.timestamp.and_utc().timestamp() as f64)
                * 1000.0;

            let predicted_block_number = reference_block.number as f64
                + (delta_millis / average_block_time_millis as f64).round();
            let predicted_block_number = predicted_block_number as u64;

            let range_lower_bound = predicted_block_number - BLOCKS_BATCH_SIZE / 2;
            let range_upper_bound =
                (predicted_block_number + BLOCKS_BATCH_SIZE / 2).min(latest_safe_block.number as u64);

            let blocks = self
                .fetch_blocks_in_range(range_lower_bound, range_upper_bound)
                .await?;

            if blocks.is_empty() {
                anyhow::bail!(
                    "No blocks fetched in range {range_lower_bound} to {range_upper_bound}"
                );
            }

            let first_block_in_range_timestamp = blocks
                .first()
                .map(|block| block.timestamp.and_utc().timestamp())
                .unwrap();
            let last_block_in_range_timestamp = blocks
                .last()
                .map(|block| block.timestamp.and_utc().timestamp())
                .unwrap();

            if first_block_in_range_timestamp <= timestamp_unix
                && last_block_in_range_timestamp >= timestamp_unix
            {
                for block in blocks.iter().rev() {
                    if block.timestamp.and_utc().timestamp() > timestamp_unix {
                        continue;
                    }

                    let block = BlockNumberAndTimestamp {
                        number: block.number,
                        timestamp: block.timestamp,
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

        anyhow::bail!(
            "Could not resolve block at timestamp {timestamp} after {BLOCK_AT_TIMESTAMP_MAX_ATTEMPTS} attempts"
        );
    }

    async fn fetch_latest_safe_block_and_calculate_average_block_time_millis(
        &self,
    ) -> anyhow::Result<(BlockNumberAndTimestamp, u64)> {
        self.rate_limiter.until_ready().await;
        let latest_fetched_slot = self
            .rpc_client
            .get_slot()
            .await
            .context("Could not fetch latest slot")?;

        self.rate_limiter.until_ready().await;
        let latest_slot_timestamp = self
            .rpc_client
            .get_block_time(latest_fetched_slot)
            .await
            .context("Could not fetch latest slot timestamp")?;

        let previous_slot_number = latest_fetched_slot - AVERAGE_SLOT_TIME_MILLIS_RANGE;

        self.rate_limiter.until_ready().await;
        let previous_slot_timestamp = self
            .rpc_client
            .get_block_time(previous_slot_number)
            .await
            .with_context(|| format!("Could not fetch slot with number {previous_slot_number}"))?;

        let latest_block = BlockNumberAndTimestamp {
            number: latest_fetched_slot as i64,
            timestamp: DateTime::from_timestamp(latest_slot_timestamp, 0)
                .unwrap()
                .naive_utc(),
        };

        let previous_block = BlockNumberAndTimestamp {
            number: previous_slot_number as i64,
            timestamp: DateTime::from_timestamp(previous_slot_timestamp, 0)
                .unwrap()
                .naive_utc(),
        };

        let average_block_time_millis =
            calculate_average_block_time_millis(&previous_block, &latest_block);

        Ok((latest_block, average_block_time_millis))
    }

    async fn fetch_latest_safe_block(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        self.rate_limiter.until_ready().await;
        let latest_slot = self.rpc_client.get_slot().await.with_context(|| {
            format!(
                "Could not fetch latest safe block from RPC on chain with id {}",
                self.chain_id
            )
        })?;

        let latest_safe_slot = latest_slot - self.safe_slot_offset;

        self.rate_limiter.until_ready().await;
        let timestamp = self
            .rpc_client
            .get_block_time(latest_safe_slot)
            .await
            .with_context(|| {
                format!(
                    "Could not fetch block at safe slot {} from RPC on chain with id {}",
                    latest_safe_slot, self.chain_id
                )
            })?;

        Ok(BlockNumberAndTimestamp {
            number: latest_slot as i64,
            timestamp: DateTime::from_timestamp(timestamp, 0).unwrap().naive_utc(),
        })
    }

    async fn fetch_blocks_in_range(
        &self,
        from_number: u64,
        to_number: u64,
    ) -> anyhow::Result<Vec<BlockNumberAndTimestamp>> {
        if from_number >= to_number {
            anyhow::bail!("Invalid range: from ({from_number}) >= to ({to_number})");
        }

        let mut futures = FuturesUnordered::<_>::new();
        for slot in from_number..to_number {
            self.rate_limiter.until_ready().await;
            futures.push(
                self.rpc_client
                    .get_block_time(slot)
                    .map_ok(move |timestamp| {
                        (
                            slot,
                            DateTime::from_timestamp(timestamp, 0).unwrap().naive_utc(),
                        )
                    }),
            );
        }

        let mut blocks = Vec::with_capacity((to_number - from_number) as usize);
        while let Some(result) = futures.next().await {
            if let Ok((slot, timestamp)) = result {
                blocks.push(BlockNumberAndTimestamp {
                    number: slot as i64,
                    timestamp,
                });
            }
        }

        Ok(blocks)
    }
}

fn calculate_average_block_time_millis(
    block0: &BlockNumberAndTimestamp,
    block1: &BlockNumberAndTimestamp,
) -> u64 {
    let blocks_amount = block0.number.abs_diff(block1.number) as f64;
    let seconds_amount = block0
        .timestamp
        .and_utc()
        .timestamp()
        .abs_diff(block1.timestamp.and_utc().timestamp()) as f64;
    ((seconds_amount / blocks_amount) * 1000.0).round() as u64
}

// Uncomment to run quick tests
// #[cfg(test)]
// mod test {
//     use super::*;

//     #[tokio::test]
//     async fn test_fetch_block_at() {
//         let rpc_client = Arc::new(RpcClient::new("https://api.mainnet.solana.com".to_string()));
//         let resolver = BlocksResolver::new(100, rpc_client.clone(), 5, 10);

//         let block = resolver
//             .resolve_at_timestamp(DateTime::from_timestamp(1775719325, 0).unwrap().naive_utc())
//             .await
//             .unwrap();

//         assert_eq!(block.number, 412023106);
//     }
// }
