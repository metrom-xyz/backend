use alloy::primitives::U256;
use chrono::NaiveDateTime;

use crate::traits::{BaseUpdateEvent, DataSource, Update};

use metrom_commons::types::{
    address::Address, amm_pool_id::AmmPoolId, positions::BaseWeightedPositions,
};

#[derive(Debug)]
pub struct TokenAddressWithTvl {
    pub address: Address,
    pub tvl: f64,
}

#[derive(Debug)]
pub struct FullRangeLiquidityAmmPool {
    pub liquidity: U256,
    pub tokens: Vec<TokenAddressWithTvl>,
}

#[async_trait::async_trait]
pub trait FullRangeLiquidityProcessableAmmDataSource: DataSource {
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

mockall::mock! {
    pub FullRangeLiquidityAmm {}

    #[async_trait::async_trait]
    impl FullRangeLiquidityProcessableAmmDataSource for FullRangeLiquidityAmm {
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
    impl DataSource for FullRangeLiquidityAmm {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
