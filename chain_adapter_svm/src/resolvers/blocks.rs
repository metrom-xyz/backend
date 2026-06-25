use std::{num::NonZeroU32, sync::Arc, time::Duration};

use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::types::BlockNumberAndTimestamp;
use moka::future::Cache;
use solana_client::nonblocking::rpc_client::RpcClient;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

const RESOLVED_BLOCK_CACHE_TTL_SECONDS: u64 = 60 * 60;

pub struct BlocksResolver {
    chain_id: i32,
    db: Arc<Db>,
    rpc_client: Arc<RpcClient>,
    rate_limiter: DefaultDirectRateLimiter,
    safe_slot_offset: u64,
    block_cache: Cache<NaiveDateTime, BlockNumberAndTimestamp>,
}

impl BlocksResolver {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        rpc_client: Arc<RpcClient>,
        max_rps: u32,
        safe_slot_offset: u64,
    ) -> Self {
        Self {
            chain_id,
            db,
            rpc_client,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
            safe_slot_offset,
            block_cache: Cache::builder()
                .time_to_live(Duration::from_secs(RESOLVED_BLOCK_CACHE_TTL_SECONDS))
                .build(),
        }
    }

    pub async fn resolve_latest_safe(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        self.rate_limiter.until_ready().await;
        let latest_slot = self
            .rpc_client
            .get_slot()
            .await
            .context("Could not fetch latest slot")?;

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

    pub async fn resolve_at_timestamp(
        &self,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<BlockNumberAndTimestamp> {
        self.block_cache
            .try_get_with(timestamp, self.read_sampled_block(timestamp))
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "Could not resolve block at timestamp {timestamp} on chain with id {}: {err:#}",
                    self.chain_id
                )
            })
    }

    async fn read_sampled_block(
        &self,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<BlockNumberAndTimestamp> {
        self.db
            .read_block_at_or_before(self.chain_id, timestamp)
            .await
            .with_context(|| {
                format!(
                    "Could not read sampled block at or before timestamp {timestamp} on chain with id {}",
                    self.chain_id
                )
            })?
            .with_context(|| {
                format!(
                    "No sampled block at or before timestamp {timestamp} on chain with id {}; the timestamp is outside the retained sampling window",
                    self.chain_id
                )
            })
    }
}

pub async fn run_block_sampler(
    chain_id: i32,
    db: Arc<Db>,
    rpc_client: Arc<RpcClient>,
    max_rps: u32,
    safe_slot_offset: u64,
    sample_interval: Duration,
    retention: Duration,
) {
    let rate_limiter = RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap()));
    let retention = chrono::Duration::from_std(retention)
        .unwrap_or_else(|_| chrono::Duration::seconds(30 * 60));
    let mut ticker = tokio::time::interval(sample_interval);
    loop {
        ticker.tick().await;
        if let Err(error) = sample_safe_block(
            chain_id,
            &db,
            &rpc_client,
            &rate_limiter,
            safe_slot_offset,
            retention,
        )
        .await
        {
            tracing::error!("Could not sample safe block on chain with id {chain_id}: {error:#}");
        }
    }
}

async fn sample_safe_block(
    chain_id: i32,
    db: &Arc<Db>,
    rpc_client: &Arc<RpcClient>,
    rate_limiter: &DefaultDirectRateLimiter,
    safe_slot_offset: u64,
    retention: chrono::Duration,
) -> anyhow::Result<()> {
    rate_limiter.until_ready().await;
    let head_slot = rpc_client
        .get_slot()
        .await
        .context("Could not fetch latest slot")?;
    let safe_slot = head_slot.saturating_sub(safe_slot_offset);

    rate_limiter.until_ready().await;
    let time = rpc_client
        .get_block_time(safe_slot)
        .await
        .with_context(|| format!("Could not fetch block time at safe slot {safe_slot}"))?;
    let timestamp = DateTime::from_timestamp(time, 0).unwrap().naive_utc();

    db.write_block(chain_id, safe_slot as i64, timestamp)
        .await
        .with_context(|| format!("Could not store sampled block {safe_slot}"))?;
    db.prune_blocks(chain_id, timestamp - retention)
        .await
        .context("Could not prune old sampled blocks")?;

    Ok(())
}
