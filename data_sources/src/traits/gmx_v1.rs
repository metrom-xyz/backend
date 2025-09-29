use std::collections::{HashMap, HashSet};

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, positions::BaseWeightedPositions};

use crate::traits::{BaseUpdateEvent, DataSource, Update};

#[derive(Debug)]
pub struct GmxV1Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub tvl: U256,
    pub usd_tvl: f64,
}

#[async_trait::async_trait]
pub trait GmxV1DataSource: DataSource {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
    ) -> anyhow::Result<BaseWeightedPositions>;

    async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<BaseUpdateEvent>>>;

    async fn fetch_collaterals(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, GmxV1Collateral>>;
}

mockall::mock! {
    pub GmxV1 {}

    #[async_trait::async_trait]
    impl GmxV1DataSource for GmxV1 {
        async fn fetch_positions_at_block(
            &self,
            block_number: i64,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<BaseUpdateEvent>>>;

        async fn fetch_collaterals(
            &self,
            addresses: HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, GmxV1Collateral>>;
    }

    #[async_trait::async_trait]
    impl DataSource for GmxV1 {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
