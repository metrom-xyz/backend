use chrono::NaiveDateTime;
use metrom_commons::types::{
    amm_pool_id::AmmPoolId,
    positions::{
        BaseWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
        MixedAmmPoolLiquidityPositions,
    },
};

use crate::traits::{
    BaseUpdateEvent, DataSource, Update,
    amm::{
        concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource,
        },
        full_range_liquidity::{
            FullRangeLiquidityAmmPool, FullRangeLiquidityProcessableAmmDataSource,
        },
        ticks::{
            ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState, Tick,
            TicksAmmDataSource,
        },
    },
};

#[derive(Debug)]
pub enum MixedLiquidityAmmPool {
    Concentrated(ConcentratedLiquidityAmmPool),
    FullRange(FullRangeLiquidityAmmPool),
}

#[derive(Debug)]
pub enum MixedLiquidityAmmPoolUpdateEvents {
    Concentrated(Vec<Update<ConcentratedAmmPoolUpdateEvent>>),
    FullRange(Vec<Update<BaseUpdateEvent>>),
}

#[async_trait::async_trait]
pub trait MixedLiquidityProcessableAmmDataSource:
    DataSource
    + ConcentratedLiquidityProcessableAmmDataSource
    + FullRangeLiquidityProcessableAmmDataSource
{
    async fn fetch_mixed_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<MixedLiquidityAmmPool>;

    async fn fetch_mixed_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<MixedAmmPoolLiquidityPositions>;

    fn as_concentrated_liquidity(&self) -> &dyn ConcentratedLiquidityProcessableAmmDataSource;

    fn as_full_range_liquidity(&self) -> &dyn FullRangeLiquidityProcessableAmmDataSource;
}

mockall::mock! {
    pub MixedLiquidityAmm {}

    #[async_trait::async_trait]
    impl MixedLiquidityProcessableAmmDataSource for MixedLiquidityAmm {
        async fn fetch_mixed_pool_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<MixedLiquidityAmmPool>;

        async fn fetch_mixed_positions_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<MixedAmmPoolLiquidityPositions>;

        fn as_concentrated_liquidity(&self) -> &dyn ConcentratedLiquidityProcessableAmmDataSource;

        fn as_full_range_liquidity(&self) -> &dyn FullRangeLiquidityProcessableAmmDataSource;
    }

    #[async_trait::async_trait]
    impl ConcentratedLiquidityProcessableAmmDataSource for MixedLiquidityAmm {
        fn supports_jit_indexing(&self) -> bool;

        async fn pool_ready(
            &self,
            pool_id: AmmPoolId,
            timestamp: NaiveDateTime,
        ) -> anyhow::Result<bool>;

        async fn register_jit_indexing_task(
            &self,
            pool_id: AmmPoolId,
            campaign_id: alloy::primitives::B256,
            from_time: NaiveDateTime,
            to_time: NaiveDateTime,
        ) -> anyhow::Result<()>;

        async fn fetch_concentrated_pool_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;

        async fn fetch_concentrated_positions_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions>;

        fn supports_fetch_concentrated_updates_in_range(&self) -> bool;

        async fn fetch_concentrated_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl FullRangeLiquidityProcessableAmmDataSource for MixedLiquidityAmm {
        async fn fetch_full_range_pool_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<FullRangeLiquidityAmmPool>;

        async fn fetch_full_range_positions_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<BaseWeightedPositions>;

        fn supports_fetch_full_range_updates_in_range(&self) -> bool;

        async fn fetch_full_range_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<BaseUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl TicksAmmDataSource for MixedLiquidityAmm {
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
    impl DataSource for MixedLiquidityAmm {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
