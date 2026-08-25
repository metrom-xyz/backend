pub mod priceable;
mod processable;
mod ticks;

use std::time::Duration;

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::amm_pool_id::AmmPoolId,
};

use crate::traits::DataSource;

const REGISTER_TIMEOUT: Duration = Duration::from_secs(10);

struct IndexingCheckpoint {
    last_indexed_block: i64,
    active: bool,
}

pub struct HypersyncIndexedVelodromeClient {
    chain_id: i32,
    pool: Pool,
    indexer_endpoint: String,
    http: RetryableReqwestClient,
}

impl HypersyncIndexedVelodromeClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        indexer_endpoint: String,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
            indexer_endpoint: indexer_endpoint.trim_end_matches('/').to_string(),
            http: get_retryable_http_client(REGISTER_TIMEOUT)?,
        })
    }

    async fn checkpoint(&self, pool_id: AmmPoolId) -> anyhow::Result<Option<IndexingCheckpoint>> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_indexed_block, active
                FROM indexing_checkpoints
                WHERE chain_id = $1 AND pool_address = $2",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch indexing checkpoint for pool {pool_id} on chain {}",
                    self.chain_id
                )
            })?;

        match row {
            Some(row) => Ok(Some(IndexingCheckpoint {
                last_indexed_block: row.try_get("last_indexed_block")?,
                active: row.try_get("active")?,
            })),
            None => Ok(None),
        }
    }

    /// The versioned tables can only answer "latest version at or before the
    /// requested block", so a pool whose backfill has not reached that block
    /// would silently serve stale state instead of failing. Every at-block read
    /// goes through this gate first.
    async fn enforce_indexed_through(
        &self,
        pool_id: AmmPoolId,
        block_number: i64,
    ) -> anyhow::Result<()> {
        let checkpoint = self.checkpoint(pool_id).await?.ok_or_else(|| {
            anyhow::anyhow!(
                "Pool {pool_id} is not registered with the indexer on chain {}",
                self.chain_id
            )
        })?;

        if checkpoint.last_indexed_block < block_number {
            anyhow::bail!(
                "Indexer for pool {pool_id} on chain {} is at block {}, requested {block_number}; backfill still catching up",
                self.chain_id,
                checkpoint.last_indexed_block,
            );
        }

        Ok(())
    }

    fn block_number_param(block_number: i64) -> anyhow::Result<U256> {
        U256::try_from(block_number)
            .with_context(|| format!("Could not convert block number {block_number} to numeric"))
    }
}

#[async_trait::async_trait]
impl DataSource for HypersyncIndexedVelodromeClient {
    /// The indexer caught-up state is per-pool, not per-chain, and pools are
    /// backfilled independently. Per-pool readiness is checked in `pool_ready`
    /// and, against the exact block being read, in every at-block fetch, so we
    /// always answer `true` here and let those produce the precise error.
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        Ok(true)
    }
}
