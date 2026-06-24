use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::types::BlockNumberAndTimestamp;
use moka::future::Cache;
use solana_client::nonblocking::rpc_client::RpcClient;
use std::{num::NonZeroU32, sync::Arc, time::Duration};

const NOMINAL_SLOTS_PER_SECOND: f64 = 3.0;
const LOWER_ANCHOR_BACKOFF_SLOTS: u64 = 50_000;
const MAX_LOWER_ANCHOR_BACKOFFS: u32 = 8;
const MAX_SEARCH_STEPS: u32 = 32;
const MAX_GET_BLOCKS_RANGE: u64 = 490_000;
const HEAD_SLOT_CACHE_TTL_SECONDS: u64 = 10;
const FINAL_WINDOW_SLOTS: u64 = 4_096;
const NODE_RETRY_ATTEMPTS: u32 = 5;

pub struct BlocksResolver {
    chain_id: i32,
    rate_limiter: DefaultDirectRateLimiter,
    rpc_client: Arc<RpcClient>,
    safe_slot_offset: u64,
    block_at_timestamp_cache: Cache<NaiveDateTime, BlockNumberAndTimestamp>,
    head_slot_cache: Cache<(), u64>,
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
            // the head slot only feeds the safe-slot floor, which already lags by
            // safe_slot_offset, so a short TTL collapses the per-resolve get_slot
            // bursts without meaningfully staling the result
            head_slot_cache: Cache::builder()
                .time_to_live(Duration::from_secs(HEAD_SLOT_CACHE_TTL_SECONDS))
                .build(),
        }
    }

    async fn head_slot(&self) -> anyhow::Result<u64> {
        if let Some(slot) = self.head_slot_cache.get(&()).await {
            return Ok(slot);
        }
        self.rate_limiter.until_ready().await;
        let slot = self
            .rpc_client
            .get_slot()
            .await
            .context("Could not fetch latest slot")?;
        self.head_slot_cache.insert((), slot).await;
        Ok(slot)
    }

    pub async fn resolve_latest_safe(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        self.fetch_latest_safe_block().await
    }

    pub async fn resolve_at_timestamp(
        &self,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<BlockNumberAndTimestamp> {
        self.block_at_timestamp_cache
            .try_get_with(timestamp, self.resolve_uncached(timestamp))
            .await
            .map_err(|err| {
                anyhow::anyhow!("Could not resolve block at timestamp {timestamp}: {err:#}")
            })
    }

    async fn resolve_uncached(
        &self,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<BlockNumberAndTimestamp> {
        let target = timestamp.and_utc().timestamp();

        let head_slot = self.head_slot().await?;
        let safe_slot = head_slot.saturating_sub(self.safe_slot_offset);
        let (mut hi, mut t_hi) = self.confirmed_block_at_or_after(safe_slot).await?;

        if target >= t_hi {
            let (slot, time) = self
                .largest_confirmed_at_or_before(hi, t_hi, head_slot, target)
                .await?;
            let block = BlockNumberAndTimestamp {
                number: slot as i64,
                timestamp: DateTime::from_timestamp(time, 0).unwrap().naive_utc(),
            };
            return Ok(block);
        }

        let estimated_slot =
            (hi as f64 - (t_hi - target) as f64 * NOMINAL_SLOTS_PER_SECOND).max(0.0) as u64;
        let (mut lo, mut t_lo) = self.confirmed_block_at_or_after(estimated_slot).await?;
        let mut guess = estimated_slot;
        let mut backoff = LOWER_ANCHOR_BACKOFF_SLOTS;
        let mut backoffs = 0;
        while t_lo > target {
            if guess == 0 || backoffs >= MAX_LOWER_ANCHOR_BACKOFFS {
                anyhow::bail!(
                    "Could not bracket a block at or before timestamp {timestamp} on chain with id {}",
                    self.chain_id
                );
            }
            guess = guess.saturating_sub(backoff);
            backoff = backoff.saturating_mul(2);
            backoffs += 1;
            (lo, t_lo) = self.confirmed_block_at_or_after(guess).await?;
        }

        let mut best_slot = lo;
        let mut best_time = t_lo;

        for _ in 0..MAX_SEARCH_STEPS {
            if hi - lo <= FINAL_WINDOW_SLOTS || t_hi - t_lo <= 1 {
                break;
            }

            let frac = ((target - t_lo) as f64 / (t_hi - t_lo) as f64).clamp(0.0, 1.0);
            let interpolated = (lo + ((hi - lo) as f64 * frac) as u64).clamp(lo + 1, hi - 1);

            let (slot, time) = self.confirmed_block_at_or_after(interpolated).await?;
            if slot >= hi {
                hi = interpolated;
                continue;
            }

            if time <= target {
                best_slot = slot;
                best_time = time;
                lo = slot;
                t_lo = time;
            } else {
                hi = slot;
                t_hi = time;
            }
        }

        (best_slot, best_time) = self
            .largest_confirmed_at_or_before(best_slot, best_time, hi - 1, target)
            .await?;

        let block = BlockNumberAndTimestamp {
            number: best_slot as i64,
            timestamp: DateTime::from_timestamp(best_time, 0).unwrap().naive_utc(),
        };
        Ok(block)
    }

    async fn fetch_latest_safe_block(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        let latest_slot = self.head_slot().await?;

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

    async fn confirmed_block_at_or_after(&self, slot: u64) -> anyhow::Result<(u64, i64)> {
        let slots = self
            .rpc_with_retry(|| self.rpc_client.get_blocks_with_limit(slot, 1))
            .await
            .with_context(|| format!("Could not fetch confirmed slot at or after {slot}"))?;
        let found = *slots
            .first()
            .with_context(|| format!("No confirmed slot at or after {slot}"))?;
        Ok((found, self.fetch_block_time(found).await?))
    }

    async fn largest_confirmed_at_or_before(
        &self,
        anchor_slot: u64,
        anchor_time: i64,
        upper_slot: u64,
        target: i64,
    ) -> anyhow::Result<(u64, i64)> {
        if upper_slot <= anchor_slot {
            return Ok((anchor_slot, anchor_time));
        }

        let from = anchor_slot + 1;
        let to = upper_slot.min(from.saturating_add(MAX_GET_BLOCKS_RANGE - 1));
        let slots = self
            .rpc_with_retry(|| self.rpc_client.get_blocks(from, Some(to)))
            .await
            .with_context(|| format!("Could not fetch confirmed slots in range {from} to {to}"))?;

        let mut best = (anchor_slot, anchor_time);
        let (mut low, mut high) = (0usize, slots.len());
        while low < high {
            let mid = low + (high - low) / 2;
            let time = self.fetch_block_time(slots[mid]).await?;
            if time <= target {
                best = (slots[mid], time);
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        Ok(best)
    }

    async fn fetch_block_time(&self, slot: u64) -> anyhow::Result<i64> {
        self.rpc_with_retry(|| self.rpc_client.get_block_time(slot))
            .await
            .with_context(|| format!("Could not fetch block time for slot {slot}"))
    }

    async fn rpc_with_retry<T, E, Fut>(&self, operation: impl Fn() -> Fut) -> Result<T, E>
    where
        E: std::fmt::Display,
        Fut: std::future::Future<Output = Result<T, E>>,
    {
        let mut attempt = 0;
        loop {
            self.rate_limiter.until_ready().await;
            match operation().await {
                Ok(value) => return Ok(value),
                Err(error) => {
                    attempt += 1;
                    let message = error.to_string();
                    let node_behind = message.contains("-32001")
                        || message.contains("cleaned up")
                        || message.contains("does not exist on node");
                    if node_behind && attempt < NODE_RETRY_ATTEMPTS {
                        continue;
                    }
                    return Err(error);
                }
            }
        }
    }
}

// Uncomment to run quick tests
#[cfg(test)]
mod test {
    use super::*;

    #[tokio::test]
    async fn test_fetch_block_at() {
        let rpc_client = Arc::new(RpcClient::new("https://api.mainnet.solana.com".to_string()));
        let resolver = BlocksResolver::new(100, rpc_client.clone(), 5, 10);

        let block = resolver
            .resolve_at_timestamp(DateTime::from_timestamp(1775719325, 0).unwrap().naive_utc())
            .await
            .unwrap();

        assert_eq!(block.number, 412023106);
    }

}
