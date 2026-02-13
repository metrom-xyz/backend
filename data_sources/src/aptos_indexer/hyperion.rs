pub mod priceable;
pub mod processable;
pub mod ticks;

use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::db::DbConnectError;

use crate::{
    aptos_indexer::utils::check_indexer_ready,
    traits::{DataSource, tokenized_vault::TokenizedVaultDataSource},
};

pub struct HyperionAptosIndexerClient {
    chain_id: i32,
    pool: Pool,
    tokenized_vaults: Vec<Box<dyn TokenizedVaultDataSource>>,
}

impl HyperionAptosIndexerClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        tokenized_vaults: Vec<Box<dyn TokenizedVaultDataSource>>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
            tokenized_vaults,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for HyperionAptosIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_indexer_ready(self.chain_id, &self.pool, timestamp).await
    }
}

pub struct HyperionPriceableAptosIndexerClient {
    chain_id: i32,
    pool: Pool,
    supports_get_all_pools_with_tvl: bool,
    fee_unit: Option<u32>,
    dex: String,
}

impl HyperionPriceableAptosIndexerClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        supports_get_all_pools_with_tvl: bool,
        fee_unit: Option<u32>,
        dex: String,
    ) -> Result<Self, DbConnectError> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
            supports_get_all_pools_with_tvl,
            fee_unit,
            dex,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for HyperionPriceableAptosIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_indexer_ready(self.chain_id, &self.pool, timestamp).await
    }
}
