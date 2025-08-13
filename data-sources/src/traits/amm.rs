use std::collections::HashMap;

use alloy::primitives::{Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    amm::Amm,
    amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType,
    positions::{
        BaseWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
        MixedAmmPoolLiquidityPositions,
    },
};

use crate::traits::{BaseUpdateEvent, Update};

#[derive(Debug)]
pub enum ConcentratedAmmPoolUpdateEvent {
    LiquidityChange {
        position_id: Bytes,
        owner: Address,
        lower_tick: i32,
        upper_tick: i32,
        delta: I256,
        tokenized_vault_id: Option<Bytes>,
    },
    LiquidityTransfer {
        position_id: Bytes,
        to: Address,
    },
    SwapChange {
        tick: i32,
        sqrt_price_x96: U256,
    },
    TokenizedVaultLiquidityChange {
        vault_id: Bytes,
        owner: Address,
        delta: I256,
    },
    TokenizedVaultLiquidityTransfer {
        vault_id: Bytes,
        owner: Address,
        to: Address,
        amount: U256,
    },
}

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

#[derive(Debug)]
pub enum MixedLiquidityAmmPoolUpdateEvents {
    Concentrated(Vec<Update<ConcentratedAmmPoolUpdateEvent>>),
    FullRange(Vec<Update<BaseUpdateEvent>>),
}

macro_rules! define_campaigns_processable_amm_data_source_client_trait {
    ($name:ident, $positions:ty, $updates:ty, [$($additional_traits:ident),*]) => {
        #[async_trait::async_trait]
        pub trait $name: Send + Sync + 'static $(+ $additional_traits)* {
            async fn fetch_initial_campaign_positions(
                &self,
                block_number: i64,
                pool_id: AmmPoolId,
            ) -> anyhow::Result<$positions>;

            async fn fetch_pool_updates_in_range(
                &self,
                pool_id: AmmPoolId,
                from: NaiveDateTime,
                to: NaiveDateTime,
            ) -> anyhow::Result<$updates>;
        }
    };
}

define_campaigns_processable_amm_data_source_client_trait!(
    ConcentratedLiquidityProcessableAmmDataSource,
    ConcentratedAmmPoolLiquidityPositions,
    Vec<Update<ConcentratedAmmPoolUpdateEvent>>,
    [TicksAmmDataSource]
);

define_campaigns_processable_amm_data_source_client_trait!(
    FullRangeLiquidityProcessableAmmDataSource,
    BaseWeightedPositions,
    Vec<Update<BaseUpdateEvent>>,
    []
);

define_campaigns_processable_amm_data_source_client_trait!(
    CarbonLiquidityProcessableAmmDataSource,
    ConcentratedAmmPoolLiquidityPositions,
    Vec<Update<CarbonAmmPoolUpdateEvent>>,
    [TicksAmmDataSource]
);

#[async_trait::async_trait]
pub trait MixedLiquidityProcessableAmmDataSource:
    Send
    + Sync
    + 'static
    + ConcentratedLiquidityProcessableAmmDataSource
    + FullRangeLiquidityProcessableAmmDataSource
{
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<MixedAmmPoolLiquidityPositions>;

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<MixedLiquidityAmmPoolUpdateEvents>;

    fn as_concentrated_liquidity(&self) -> &dyn ConcentratedLiquidityProcessableAmmDataSource;

    fn as_full_range_liquidity(&self) -> &dyn FullRangeLiquidityProcessableAmmDataSource;
}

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

#[derive(Debug)]
pub struct PriceableAmmPool<T> {
    pub id: AmmPoolId,
    pub dex: String,
    pub amm: Amm,
    pub liquidity_type: AmmPoolLiquidityType,
    pub liquidity: U256,
    pub tokens: Vec<T>,
    pub fee: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct PriceableToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
    // This is the price of the token expressed in units of
    // token0 in the pool (how much token0 is required to get
    // 1 unit of this token). This will be 1 for the token0
    // in the pool
    pub token0_price: f64,
}

#[async_trait::async_trait]
pub trait PriceableAmmDataSource: Send + Sync + 'static {
    fn supports_get_all_pools_with_tvl(&self) -> bool;

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>>;
}

#[derive(Debug, Clone)]
pub struct TokenWithTvl {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
}

#[async_trait::async_trait]
pub trait BaseTokenAmmDataSource: Send + Sync + 'static {
    async fn fetch_priceable_pools_by_ids(
        &self,
        base_token_addresses: &[Address],
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>>;

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>>;
}
