use std::collections::{HashMap, HashSet};

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::traits::DataSource;

#[derive(Debug, Clone)]
pub struct Erc4626Vault {
    pub address: Address,
    pub name: String,
    pub symbol: String,
    pub asset: Address,
    pub asset_decimals: i32,
    pub total_assets: U256,
    pub usd_tvl: f64,
}

#[async_trait::async_trait]
pub trait Erc4626DataSource: DataSource {
    async fn fetch_vaults(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, Erc4626Vault>>;
}

mockall::mock! {
    pub Erc4626Vault {}

    #[async_trait::async_trait]
    impl Erc4626DataSource for Erc4626Vault {
        async fn fetch_vaults(
            &self,
            addresses: HashSet<Address>
        ) -> anyhow::Result<HashMap<Address, Erc4626Vault>>;
    }

    #[async_trait::async_trait]
    impl DataSource for Erc4626Vault {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
