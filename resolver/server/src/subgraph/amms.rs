pub mod concentrated;
pub mod full_range;
mod pools;

use std::collections::HashMap;

use alloy::primitives::Address;
use metrom_commons::types::amm::Amm;

use super::{convert_tvl, ConvertTvlError, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

#[derive(Debug)]
pub struct PartiallyResolvedAmmPool {
    pub dex: String,
    pub amm: Amm,
    pub token_addresses: Vec<Address>,
    pub fee: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct TokenWithTvl {
    pub address: Address,
    pub decimals: i32,
    pub tvl: f64,
}

#[derive(Debug, Clone)]
pub struct FullTokenWithTvl {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
}

#[derive(Debug)]
pub struct ConcentratedPriceableAmmPool {
    pub address: Address,
    pub token0: TokenWithTvl,
    pub token1: TokenWithTvl,
    pub price: f64,
}

#[derive(Debug)]
pub struct FullRangePriceableAmmPool {
    pub address: Address,
    pub tokens: Vec<TokenWithTvl>,
}

#[derive(Debug)]
pub enum PriceableAmmPool {
    Concentrated(ConcentratedPriceableAmmPool),
    FullRange(FullRangePriceableAmmPool),
}

#[derive(Debug)]
pub struct ConcentratedFullPriceableAmmPool {
    pub dex: String,
    pub amm: Amm,
    pub address: Address,
    pub token0: FullTokenWithTvl,
    pub token1: FullTokenWithTvl,
    pub price: f64,
    pub fee: Option<f64>,
}

#[derive(Debug)]
pub struct FullRangeFullPriceableAmmPool {
    pub dex: String,
    pub amm: Amm,
    pub address: Address,
    pub tokens: Vec<FullTokenWithTvl>,
    pub fee: Option<f64>,
}

#[derive(Debug)]
pub enum FullPriceableAmmPool {
    Concentrated(ConcentratedFullPriceableAmmPool),
    FullRange(FullRangeFullPriceableAmmPool),
}

#[async_trait::async_trait]
pub trait AmmSubgraphClient: Send + Sync + 'static {
    fn dex(&self) -> String;

    fn supports_get_all_pools_with_tvl(&self) -> bool;

    async fn fetch_partially_resolved_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PartiallyResolvedAmmPool>, Box<dyn std::error::Error + Sync + Send>>;

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> Result<Vec<PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>>;

    async fn fetch_priceable_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>>;

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<FullPriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>>;
}

fn tick_to_scaled_price(tick: i32, token0_decimals: i32, token1_decimals: i32) -> f64 {
    1.0001f64.powi(tick) * 10.0f64.powi(token0_decimals - token1_decimals)
}
