use std::collections::{HashMap, HashSet};

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, positions::BaseWeightedPositions};

use crate::traits::DataSource;

#[derive(Debug)]
pub struct OdysseyStrategyAsset {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub total_deposited: U256,
    pub total_allocated: U256,
}

#[async_trait::async_trait]
pub trait OdysseyDataSource: DataSource {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        strategy_id: i32,
        asset: Address,
    ) -> anyhow::Result<BaseWeightedPositions>;

    async fn fetch_strategy_assets(
        &self,
        strategy_id: i32,
        assets: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, OdysseyStrategyAsset>>;
}

mockall::mock! {
    pub Odyssey {}

    #[async_trait::async_trait]
    impl OdysseyDataSource for Odyssey {
        async fn fetch_positions_at_block(
            &self,
            block_number: i64,
            strategy_id: i32,
            asset: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_strategy_assets(
            &self,
            strategy_ids: i32,
            assets: HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, OdysseyStrategyAsset>>;
    }

    #[async_trait::async_trait]
    impl DataSource for Odyssey {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
