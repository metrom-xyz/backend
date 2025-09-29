use alloy::primitives::{Bytes, U256};

use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm_pool_id::AmmPoolId, positions::ConcentratedAmmPoolLiquidityPositions,
};

use crate::traits::{
    DataSource, Update,
    amm::{
        concentrated_liquidity::ConcentratedLiquidityAmmPool,
        ticks::{
            ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState, Tick,
            TicksAmmDataSource,
        },
    },
};

#[derive(Debug, Default)]
pub struct CarbonAmmPoolLiquidityPositionOrder {
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: U256,
    pub active: bool,
}

#[derive(Debug)]
pub enum CarbonAmmPoolUpdateEvent {
    StrategyChange {
        id: Bytes,
        owner: Address,
        order0: CarbonAmmPoolLiquidityPositionOrder,
        order1: CarbonAmmPoolLiquidityPositionOrder,
    },
    StrategyTransfer {
        id: Bytes,
        to: Address,
    },
    StrategyDelete(Bytes),
    TickChange(i32),
}

#[async_trait::async_trait]
pub trait CarbonLiquidityProcessableAmmDataSource: DataSource + TicksAmmDataSource {
    async fn fetch_carbon_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;

    async fn fetch_carbon_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions>;

    async fn fetch_carbon_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<CarbonAmmPoolUpdateEvent>>>;
}

mockall::mock! {
    pub CarbonAmm {}

    #[async_trait::async_trait]
    impl CarbonLiquidityProcessableAmmDataSource for CarbonAmm {
        async fn fetch_carbon_pool_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;

        async fn fetch_carbon_positions_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions>;

        async fn fetch_carbon_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<CarbonAmmPoolUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl TicksAmmDataSource for CarbonAmm {
        async fn fetch_pool_state_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedLiquidityPoolState>;

        async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick>;

        async fn fetch_pool_ticks_in_range(
            &self,
            pool_id: AmmPoolId,
            lower_idx: i32,
            upper_idx: i32,
        ) -> anyhow::Result<Vec<Tick>>;

        async fn fetch_active_tick_and_liquidity_in_range(
            &self,
            pool_id: AmmPoolId,
            lower_idx: i32,
            upper_idx: i32,
        ) -> anyhow::Result<ActiveTickAndLiquidityInRange>;
    }

    #[async_trait::async_trait]
    impl DataSource for CarbonAmm {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
