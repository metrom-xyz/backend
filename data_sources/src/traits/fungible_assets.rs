use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, positions::BaseWeightedPosition};

use crate::traits::DataSource;

#[async_trait::async_trait]
pub trait FungibleAssetsDataSource: DataSource {
    async fn fetch_current_positions(
        &self,
        asset_addresses: Vec<Address>,
    ) -> anyhow::Result<Vec<BaseWeightedPosition>>;
}

mockall::mock! {
    pub FungibleAssets {}

    #[async_trait::async_trait]
    impl FungibleAssetsDataSource for FungibleAssets {
        async fn fetch_current_positions(
            &self,
            asset_addresses: Vec<Address>,
        ) -> anyhow::Result<Vec<BaseWeightedPosition>>;
    }

    #[async_trait::async_trait]
    impl DataSource for FungibleAssets {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
