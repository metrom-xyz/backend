mod priceable;
mod processable;
mod ticks;

use std::time::Duration;

use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::clients::{RetryableReqwestClient, get_retryable_http_client};

use crate::traits::DataSource;

const REGISTER_TIMEOUT: Duration = Duration::from_secs(10);
const ORCA_API_TIMEOUT: Duration = Duration::from_secs(15);

pub struct OrcaSvmIndexerClient {
    chain_id: i32,
    pool: Pool,
    indexer_endpoint: String,
    http: RetryableReqwestClient,
}

impl OrcaSvmIndexerClient {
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
}

#[async_trait::async_trait]
impl DataSource for OrcaSvmIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT MIN(last_success_timestamp) AS min_timestamp
                FROM indexing_checkpoints
                WHERE chain_id = $1 AND active = TRUE",
                &[&self.chain_id],
            )
            .await?;
        let min_timestamp: Option<NaiveDateTime> = row.try_get("min_timestamp")?;
        Ok(min_timestamp.is_some_and(|min_timestamp| min_timestamp >= timestamp))
    }
}

pub struct OrcaPriceableSvmIndexerClient {
    chain_id: i32,
    pool: Pool,
    http: RetryableReqwestClient,
    api_url: String,
    dex: String,
    fee_unit: Option<u32>,
    supports_get_all_pools_with_tvl: bool,
}

impl OrcaPriceableSvmIndexerClient {
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        api_url: String,
        dex: String,
        fee_unit: Option<u32>,
        supports_get_all_pools_with_tvl: bool,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
            http: get_retryable_http_client(ORCA_API_TIMEOUT)?,
            api_url: api_url.trim_end_matches('/').to_string(),
            dex,
            fee_unit,
            supports_get_all_pools_with_tvl,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for OrcaPriceableSvmIndexerClient {
    async fn ready(&self, _timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        Ok(true)
    }
}
