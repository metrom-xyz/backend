use std::collections::HashMap;

use alloy::primitives::{U256, address, b256};
use chrono::NaiveDateTime;
use metrom_commons::types::address::{Address, B256Address};

use crate::traits::DataSource;

#[derive(Debug, Clone)]
pub struct FungibleAssetTransferEvent {
    pub block_number: i64,
    pub block_time: NaiveDateTime,
    pub log_index: i32,
    pub from: Address,
    pub to: Address,
    pub value: U256,
}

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

    fn supports_fungible_asset_updates(&self) -> bool {
        false
    }

    async fn fetch_transfers(
        &self,
        _asset: Address,
        _from_block: i64,
        _to_block: i64,
    ) -> anyhow::Result<Vec<FungibleAssetTransferEvent>> {
        anyhow::bail!("This data source does not support fungible asset transfer updates")
    }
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

        fn supports_fungible_asset_updates(&self) -> bool;

        async fn fetch_transfers(
            &self,
            asset: Address,
            from_block: i64,
            to_block: i64,
        ) -> anyhow::Result<Vec<FungibleAssetTransferEvent>>;
    }

    #[async_trait::async_trait]
    impl DataSource for FungibleAssets {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
