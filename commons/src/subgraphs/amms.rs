pub mod algebra_integral;
pub mod carbon;
pub mod croc;
pub mod curve;
pub mod nuri;
pub mod pancake_v3;
pub mod uniswap_v3;
pub mod velodrome;

use std::collections::HashMap;

use alloy::primitives::{I256, U256};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use crate::{
    clients::subgraph::SubgraphClient,
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        positions::{
            BaseWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
            MixedAmmPoolLiquidityPositions,
        },
        updates::{
            CarbonAmmPoolUpdateEvent, ConcentratedAmmPoolUpdateEvent, FullRangeAmmPoolUpdateEvent,
            MixedLiquidityAmmPoolUpdateEvents, Update,
        },
    },
};

pub trait AmmSubgraphClient: Send + Sync + 'static {
    fn dex(&self) -> String;

    fn client(&self) -> &SubgraphClient;
}

macro_rules! define_campaigns_processing_amm_subgraph_client_trait {
    ($name:ident, $positions:ty, $updates:ty, [$($additional_traits:ident),*]) => {
        #[async_trait::async_trait]
        pub trait $name: $($additional_traits +)* AmmSubgraphClient {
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

define_campaigns_processing_amm_subgraph_client_trait!(
    ConcentratedLiquidityProcessingAmmSubgraphClient,
    ConcentratedAmmPoolLiquidityPositions,
    Vec<Update<ConcentratedAmmPoolUpdateEvent>>,
    [TicksAmmSubgraphClient]
);

define_campaigns_processing_amm_subgraph_client_trait!(
    FullRangeLiquidityProcessingAmmSubgraphClient,
    BaseWeightedPositions,
    Vec<Update<FullRangeAmmPoolUpdateEvent>>,
    []
);

define_campaigns_processing_amm_subgraph_client_trait!(
    CarbonLiquidityProcessingAmmSubgraphClient,
    ConcentratedAmmPoolLiquidityPositions,
    Vec<Update<CarbonAmmPoolUpdateEvent>>,
    [TicksAmmSubgraphClient]
);

#[async_trait::async_trait]
pub trait MixedLiquidityProcessingAmmSubgraphClient:
    ConcentratedLiquidityProcessingAmmSubgraphClient + FullRangeLiquidityProcessingAmmSubgraphClient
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

    fn as_concentrated_liquidity(&self) -> &dyn ConcentratedLiquidityProcessingAmmSubgraphClient;

    fn as_full_range_liquidity(&self) -> &dyn FullRangeLiquidityProcessingAmmSubgraphClient;
}

pub struct ConcentratedLiquidityPoolState {
    pub tick: i32,
    pub sqrt_price_x96: U256,
}

#[derive(Debug, Serialize, Deserialize, Copy, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ActiveTick {
    /// The tick index
    pub idx: i32,
    #[cfg_attr(feature = "utoipa", schema(value_type = String, example = "100000"))]
    /// The active liquidity
    pub liquidity: U256,
}

pub struct LiquidityInRange {
    pub from: i32,
    pub to: i32,
    pub liquidity: U256,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Tick {
    /// The tick index
    pub idx: i32,
    #[cfg_attr(feature = "utoipa", schema(value_type = String, example = "-100000"))]
    /// The liquidity net for the tick
    pub liquidity_net: I256,
}

pub struct ActiveTickAndLiquidityInRange {
    pub active_tick: ActiveTick,
    pub liquidity_in_range: LiquidityInRange,
}

#[async_trait::async_trait]
pub trait TicksAmmSubgraphClient: AmmSubgraphClient {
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
pub trait PriceableAmmSubgraphClient: AmmSubgraphClient {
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
pub trait BaseTokenAmmSubgraphClient: AmmSubgraphClient {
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

fn convert_i32_subgraph_fee(fee: i32, fee_unit: Option<u32>) -> Option<f64> {
    fee_unit.map(|fee_unit| (fee as f64 / fee_unit as f64) * 100.0)
}
