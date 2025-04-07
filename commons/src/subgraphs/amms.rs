pub mod algebra_integral;
pub mod croc;
pub mod curve;
pub mod uniswap_v3;

use std::collections::{HashMap, HashSet};

use alloy::primitives::{ruint::FromUintError, Address, I256, U256};
use chrono::NaiveDateTime;

use crate::types::{
    amm::Amm,
    amm_pool_id::AmmPoolId,
    positions::{ConcentratedAmmPoolLiquidityPosition, FullRangeAmmPoolLiquidityPosition},
    updates::{ConcentratedAmmPoolUpdateEvent, FullRangeAmmPoolUpdateEvent, Update},
};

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

pub trait AmmSubgraphClient: Send + Sync + 'static {
    fn dex(&self) -> String;
}

#[async_trait::async_trait]
pub trait ConcentratedAmmSubgraphClient: AmmSubgraphClient {
    async fn fetch_pool_tick_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<i32>;

    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<ConcentratedAmmPoolLiquidityPosition>>;

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>>;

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
pub trait FullRangeAmmSubgraphClient: AmmSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<FullRangeAmmPoolLiquidityPosition>>;

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>>;
}

#[derive(Debug)]
pub struct PriceableAmmPool<T> {
    pub id: AmmPoolId,
    pub dex: String,
    pub amm: Amm,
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
}

fn convert_subgraph_fee(
    fee: U256,
    fee_unit: Option<u32>,
) -> Result<Option<f64>, FromUintError<u32>> {
    Ok(if let Some(fee_unit) = fee_unit {
        let fee: u32 = fee.try_into()?;
        Some((fee as f64 / fee_unit as f64) * 100.0)
    } else {
        None
    })
}

pub fn sorted_unique_addresses_combinations(
    addresses0: Vec<Address>,
    addresses1: Vec<Address>,
) -> HashSet<(Address, Address)> {
    let mut set = HashSet::new();
    for address0 in addresses0 {
        for address1 in &addresses1 {
            let address1 = *address1;
            if address0 != address1 {
                set.insert(if address0 < address1 {
                    (address0, address1)
                } else {
                    (address1, address0)
                });
            }
        }
    }
    set
}
