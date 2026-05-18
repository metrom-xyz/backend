use std::collections::HashMap;

use alloy::primitives::{U256, address, b256};
use chrono::NaiveDateTime;
use metrom_commons::types::address::{Address, B256Address};

use crate::traits::DataSource;

pub static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 4] = [
    Address::B160(address!("0000000000000000000000000000000000000000")),
    Address::B160(address!("000000000000000000000000000000000000dead")),
    Address::B256(B256Address(b256!(
        "0000000000000000000000000000000000000000000000000000000000000000"
    ))),
    Address::B256(B256Address(b256!(
        "000000000000000000000000000000000000000000000000000000000000dead"
    ))),
];

#[async_trait::async_trait]
pub trait FungibleAssetsDataSource: DataSource {
    async fn fetch_positions(
        &self,
        asset: Address,
        block_number: i64,
    ) -> anyhow::Result<HashMap<Address, U256>>;

    async fn is_asset_supported(&self, asset: Address) -> anyhow::Result<bool>;
}

mockall::mock! {
    pub FungibleAssets {}

    #[async_trait::async_trait]
    impl FungibleAssetsDataSource for FungibleAssets {
        async fn fetch_positions(
            &self,
            asset: Address,
            block_number: i64,
        ) -> anyhow::Result<HashMap<Address, U256>>;

        async fn is_asset_supported(&self, asset: Address) -> anyhow::Result<bool>;
    }

    #[async_trait::async_trait]
    impl DataSource for FungibleAssets {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
