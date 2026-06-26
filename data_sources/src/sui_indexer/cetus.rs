mod priceable;
mod processable;
mod ticks;

pub use priceable::CetusPriceableSuiClient;

use std::time::Duration;

use alloy::primitives::U256;
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use deadpool_postgres::Pool;
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::amm_pool_id::AmmPoolId,
    utils::tick_at_sqrt_price_x96,
};

use crate::{clients::gql::GqlClient, traits::DataSource};

const REGISTER_TIMEOUT: Duration = Duration::from_secs(10);

const PIPELINE_NAME: &str = "sui_cetus";

pub struct CetusSuiIndexerClient {
    chain_id: i32,
    pool: Pool,
    gql: GqlClient,
    indexer_endpoint: String,
    http: RetryableReqwestClient,
}

impl CetusSuiIndexerClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        graphql_url: String,
        indexer_endpoint: String,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
            gql: GqlClient::new(graphql_url).context("Could not build Sui GraphQL client")?,
            indexer_endpoint: indexer_endpoint.trim_end_matches('/').to_string(),
            http: get_retryable_http_client(REGISTER_TIMEOUT)?,
        })
    }

    // Event ids are big-endian (checkpoint << 64 | event sequence) u128 values, so
    // the exclusive upper bound covering every event up to and including
    // `checkpoint` is (checkpoint + 1) << 64.
    fn checkpoint_event_id_bound(checkpoint: i64) -> Vec<u8> {
        (((checkpoint as u128) + 1) << 64).to_be_bytes().to_vec()
    }

    // The pool price/tick only moves on swaps, so the state at a checkpoint is the
    // last swap through it, or the bootstrap snapshot if none happened since.
    async fn latest_swap_sqrt_x64_through(
        &self,
        pool_id: AmmPoolId,
        checkpoint: i64,
    ) -> anyhow::Result<Option<U256>> {
        let bound = Self::checkpoint_event_id_bound(checkpoint);
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT after_sqrt_price FROM swap_events
                WHERE chain_id = $1 AND pool_id = $2 AND event_id < $3
                ORDER BY event_id DESC
                LIMIT 1",
                &[&self.chain_id, &pool_id, &bound],
            )
            .await
            .with_context(|| {
                format!("Could not fetch latest swap for pool {pool_id} through checkpoint {checkpoint}")
            })?;
        Ok(match row {
            Some(row) => Some(row.try_get("after_sqrt_price")?),
            None => None,
        })
    }

    // Reconstructs the pool's (tick, Q64.96 sqrt price) at a checkpoint from the
    // bootstrap snapshot, overridden by the last swap through that checkpoint if any.
    async fn pool_state_through(
        &self,
        pool_id: AmmPoolId,
        checkpoint: i64,
        snapshot_tick: i32,
        snapshot_sqrt_price_x64: U256,
    ) -> anyhow::Result<(i32, U256)> {
        match self.latest_swap_sqrt_x64_through(pool_id, checkpoint).await? {
            Some(sqrt_price_x64) => {
                let sqrt_price_x96 = sqrt_price_x64 << 32;
                Ok((tick_at_sqrt_price_x96(sqrt_price_x96)?, sqrt_price_x96))
            }
            None => Ok((snapshot_tick, snapshot_sqrt_price_x64 << 32)),
        }
    }

    async fn pool_snapshot_checkpoint(&self, pool_id: AmmPoolId) -> anyhow::Result<i64> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT snapshot_checkpoint FROM pools WHERE chain_id = $1 AND id = $2",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch snapshot checkpoint for pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;
        Ok(row.try_get("snapshot_checkpoint")?)
    }
}

#[async_trait::async_trait]
impl DataSource for CetusSuiIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT timestamp_ms_hi_inclusive FROM watermarks WHERE pipeline = $1",
                &[&PIPELINE_NAME],
            )
            .await
            .context("Could not fetch Cetus indexer watermark")?;

        let Some(row) = row else {
            return Ok(false);
        };

        let indexed_up_to_ms: i64 = row.try_get("timestamp_ms_hi_inclusive")?;
        let indexed_up_to = DateTime::from_timestamp_millis(indexed_up_to_ms)
            .with_context(|| format!("Cetus indexer watermark {indexed_up_to_ms}ms out of range"))?
            .naive_utc();

        Ok(indexed_up_to >= timestamp)
    }
}
