use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::types::BlockNumberAndTimestamp;
use moka::future::Cache;
use solana_client::nonblocking::rpc_client::RpcClient;
use std::{num::NonZeroU32, sync::Arc, time::Duration};

const AVERAGE_SLOT_TIME_MILLIS_RANGE: u64 = 1000;
// `getBlocks` rejects ranges wider than 500k slots; keep each half-window below
// half of that so a centered window never trips the limit.
const SEARCH_HALF_WINDOW_SLOTS: u64 = 50_000;
const MAX_SEARCH_HALF_WINDOW_SLOTS: u64 = 250_000;
const MAX_WINDOW_EXPANSIONS: u32 = 4;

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

        let (latest_safe_block, average_block_time_millis) = self
            .fetch_latest_safe_block_and_calculate_average_block_time_millis()
            .await?;

        let timestamp_unix = timestamp.and_utc().timestamp();

        if timestamp_unix >= latest_safe_block.timestamp.and_utc().timestamp() {
            self.block_at_timestamp_cache
                .insert(timestamp, latest_safe_block)
                .await;
            return Ok(latest_safe_block);
        }

        let delta_millis =
            (latest_safe_block.timestamp.and_utc().timestamp() - timestamp_unix) as f64 * 1000.0;
        let estimated_slot = (latest_safe_block.number as f64
            - delta_millis / average_block_time_millis as f64)
            .max(0.0) as u64;

        let mut half_window = SEARCH_HALF_WINDOW_SLOTS;
        for _ in 0..=MAX_WINDOW_EXPANSIONS {
            let from = estimated_slot.saturating_sub(half_window);
            let to = (estimated_slot + half_window).min(latest_safe_block.number as u64);
            if from >= to {
                break;
            }

            let slots = self.fetch_confirmed_slots(from, to).await?;
            let (Some(&first_slot), Some(&last_slot)) = (slots.first(), slots.last()) else {
                half_window = (half_window * 2).min(MAX_SEARCH_HALF_WINDOW_SLOTS);
                continue;
            };

            let first_time = self.fetch_slot_time(first_slot).await?;
            let last_time = self.fetch_slot_time(last_slot).await?;

            if timestamp_unix < first_time || timestamp_unix > last_time {
                half_window = (half_window * 2).min(MAX_SEARCH_HALF_WINDOW_SLOTS);
                continue;
            }

            let mut lo = 0usize;
            let mut hi = slots.len() - 1;
            let mut best_slot = first_slot;
            let mut best_time = first_time;
            while lo <= hi {
                let mid = lo + (hi - lo) / 2;
                let mid_time = self.fetch_slot_time(slots[mid]).await?;
                if mid_time <= timestamp_unix {
                    best_slot = slots[mid];
                    best_time = mid_time;
                    lo = mid + 1;
                } else if mid == 0 {
                    break;
                } else {
                    hi = mid - 1;
                }
            }

            let block = BlockNumberAndTimestamp {
                number: best_slot as i64,
                timestamp: DateTime::from_timestamp(best_time, 0).unwrap().naive_utc(),
            };
            self.block_at_timestamp_cache.insert(timestamp, block).await;
            return Ok(block);
        }

        anyhow::bail!(
            "Could not resolve block at timestamp {timestamp}: target not bracketed within {half_window} slots of estimated slot {estimated_slot}"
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

    async fn fetch_confirmed_slots(&self, from: u64, to: u64) -> anyhow::Result<Vec<u64>> {
        self.rate_limiter.until_ready().await;
        self.rpc_client
            .get_blocks(from, Some(to))
            .await
            .with_context(|| format!("Could not fetch confirmed slots in range {from} to {to}"))
    }

    async fn fetch_slot_time(&self, slot: u64) -> anyhow::Result<i64> {
        self.rate_limiter.until_ready().await;
        self.rpc_client
            .get_block_time(slot)
            .await
            .with_context(|| format!("Could not fetch block time for slot {slot}"))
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
