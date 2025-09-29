use std::collections::{HashMap, HashSet};

use alloy::primitives::{Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, positions::BaseWeightedPositions};

use crate::traits::{DataSource, Update};

#[derive(Debug)]
pub enum LiquityV2MintedDebtUpdateEvent {
    DebtChange {
        position_id: Bytes,
        owner: Address,
        delta: I256,
    },
    TroveTransfer {
        position_id: Bytes,
        to: Address,
    },
}

#[derive(Debug)]
pub struct LiquityV2StabilityPoolUpdateEvent {
    pub position_id: Bytes,
    pub owner: Address,
    pub delta: I256,
}

#[derive(Debug)]
pub struct LiquityV2Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub tvl: U256,
    pub minted_debt: f64,
    pub stability_pool_debt: f64,
}

#[async_trait::async_trait]
pub trait LiquityV2DataSource: DataSource {
    async fn fetch_minted_debt_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions>;

    async fn fetch_minted_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2MintedDebtUpdateEvent>>>;

    async fn fetch_stability_pool_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions>;

    async fn fetch_stability_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<LiquityV2StabilityPoolUpdateEvent>>>;

    async fn fetch_collaterals(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, LiquityV2Collateral>>;
}

mockall::mock! {
    pub LiquityV2 {}

    #[async_trait::async_trait]
    impl LiquityV2DataSource for LiquityV2 {
        async fn fetch_minted_debt_positions_at_block(
            &self,
            block_number: i64,
            collateral: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_minted_debt_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<LiquityV2MintedDebtUpdateEvent>>>;

        async fn fetch_stability_pool_positions_at_block(
            &self,
            block_number: i64,
            collateral: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_stability_pool_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<LiquityV2StabilityPoolUpdateEvent>>>;

        async fn fetch_collaterals(
            &self,
            addresses: HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, LiquityV2Collateral>>;
    }

    #[async_trait::async_trait]
    impl DataSource for LiquityV2 {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
