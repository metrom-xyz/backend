use alloy::primitives::{I256, U256};
use metrom_commons::types::amm_pool_id::AmmPoolId;

pub struct ConcentratedLiquidityPoolState {
    pub tick: i32,
    pub sqrt_price_x96: U256,
}

pub struct ActiveTick {
    pub idx: i32,
    pub liquidity: U256,
}

pub struct LiquidityInRange {
    pub from: i32,
    pub to: i32,
    pub liquidity: U256,
}

pub struct Tick {
    pub idx: i32,
    pub liquidity_net: I256,
}

pub struct ActiveTickAndLiquidityInRange {
    pub active_tick: ActiveTick,
    pub liquidity_in_range: LiquidityInRange,
}

#[mockall::automock]
#[async_trait::async_trait]
pub trait TicksAmmDataSource: Send + Sync + 'static {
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
