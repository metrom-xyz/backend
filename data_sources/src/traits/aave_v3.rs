use std::collections::{HashMap, HashSet};

use alloy::primitives::{Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, positions::BaseWeightedPositions};

use crate::traits::{DataSource, Update};

#[derive(Debug)]
pub enum AaveV3UpdateEvent {
    LiquidityChange {
        position_id: Bytes,
        owner: Address,
        delta: I256,
        debt: bool,
    },
}

#[derive(Debug, Default)]
pub struct AaaveV3NetPosition {
    pub supply: f64,
    pub debts: HashMap<Address, f64>,
}

#[derive(Debug)]
pub struct AaveV3Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub supply: U256,
    pub debt: U256,
}

#[async_trait::async_trait]
pub trait AaveV3DataSource: DataSource {
    async fn fetch_supply_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions>;

    async fn fetch_debt_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions>;

    async fn fetch_net_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>>;

    async fn fetch_collaterals(
        &self,
        market: Address,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaveV3Collateral>>;

    async fn fetch_net_positions(
        &self,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>>;

    fn supports_fetch_updates_in_range(&self) -> bool;

    async fn fetch_supply_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>>;

    async fn fetch_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>>;

    async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>>;
}

mockall::mock! {
    pub AaveV3 {}

    #[async_trait::async_trait]
    impl AaveV3DataSource for AaveV3 {
        async fn fetch_supply_positions_at_block(
            &self,
            block_number: i64,
            market: Address,
            collateral: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_debt_positions_at_block(
            &self,
            block_number: i64,
            market: Address,
            collateral: Address,
        ) -> anyhow::Result<BaseWeightedPositions>;

        async fn fetch_net_positions_at_block(
            &self,
            block_number: i64,
            market: Address,
            collateral: Address,
            blacklisted_cross_borrow_collaterals: HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>>;

        async fn fetch_collaterals(
            &self,
            market: Address,
            addresses: HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, AaveV3Collateral>>;

        async fn fetch_net_positions(
            &self,
            market: Address,
            collateral: Address,
            blacklisted_cross_borrow_collaterals: HashSet<Address>,
        ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>>;

        fn supports_fetch_updates_in_range(&self) -> bool;

        async fn fetch_supply_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            market: Address,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>>;

        async fn fetch_debt_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            market: Address,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>>;

        async fn fetch_updates_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            market: Address,
            collateral: Address,
        ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl DataSource for AaveV3 {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
