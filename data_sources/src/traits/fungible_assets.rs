use std::collections::HashMap;

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, positions::BaseWeightedPosition};

use crate::traits::DataSource;

#[async_trait::async_trait]
pub trait FungibleAssetsDataSource: DataSource {
    async fn fetch_current_positions(
        &self,
        asset_addresses: Vec<Address>,
    ) -> anyhow::Result<Vec<BaseWeightedPosition>>;

    async fn fetch_total_supplies(
        &self,
        asset_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>>;
}

mockall::mock! {
    pub FungibleAssets {}

    #[async_trait::async_trait]
    impl FungibleAssetsDataSource for FungibleAssets {
        async fn fetch_current_positions(
            &self,
            asset_addresses: Vec<Address>,
        ) -> anyhow::Result<Vec<BaseWeightedPosition>>;

        async fn fetch_total_supplies(
            &self,
            asset_addresses: Vec<Address>
        ) -> anyhow::Result<HashMap<Address, U256>>;
    }

    #[async_trait::async_trait]
    impl DataSource for FungibleAssets {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
