use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::traits::DataSource;

#[derive(Debug, Clone)]
pub struct VaultSummary {
    pub address: Address,
    pub name: String,
    pub symbol: String,
    pub underlying: Address,
}

#[derive(Debug, Clone)]
pub struct VaultMetadata {
    pub address: Address,
    pub underlying: Address,
    pub underlying_decimals: u8,
    pub share_decimals: u8,
    pub total_assets: U256,
    pub total_supply: U256,
    /// Assets returned per `10^share_decimals` shares.
    pub price_per_share: U256,
}

#[async_trait::async_trait]
pub trait Erc4626VaultDataSource: DataSource {
    async fn list_vaults(&self) -> anyhow::Result<Vec<VaultSummary>>;

    async fn fetch_vault(
        &self,
        vault: Address,
        at_block: Option<i64>,
    ) -> anyhow::Result<VaultMetadata>;

    async fn fetch_vault_usd_value(
        &self,
        vault: Address,
        at_block: Option<i64>,
    ) -> anyhow::Result<f64>;
}

mockall::mock! {
    pub Erc4626Vault {}

    #[async_trait::async_trait]
    impl Erc4626VaultDataSource for Erc4626Vault {
        async fn list_vaults(&self) -> anyhow::Result<Vec<VaultSummary>>;
        async fn fetch_vault(
            &self,
            vault: Address,
            at_block: Option<i64>,
        ) -> anyhow::Result<VaultMetadata>;
        async fn fetch_vault_usd_value(
            &self,
            vault: Address,
            at_block: Option<i64>,
        ) -> anyhow::Result<f64>;
    }

    #[async_trait::async_trait]
    impl DataSource for Erc4626Vault {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
