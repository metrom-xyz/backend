use std::{collections::HashMap, net::IpAddr, sync::Arc};

use metrom_commons::{
    subgraphs::{amms::TicksAmmSubgraphClient, metrom::MetromSubgraphClient, SerdeU256},
    types::{amm::Amm, amm_pool_id::AmmPoolId, amm_pool_liquidity_type::AmmPoolLiquidityType},
    utoipa::{UtoipaAddress, UtoipaAmmPoolId, UtoipaU256},
};
use metrom_resolver_client::{
    AmmPool as ResolverAmmPool, AmmPoolWithTvl as ResolverAmmPoolWithTvl,
    AmmPoolWithTvlAndLiquidity as ResolverAmmPoolWithTvlAndLiquidity, ResolverClient,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::Db;

pub struct ChainContext {
    pub chain_id: i32,
    pub pools_minimum_usd_tvl: f64,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub ticks_amm_subgraph_clients: Arc<HashMap<String, Box<dyn TicksAmmSubgraphClient>>>,
}

pub struct CallContext {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
    pub chain_context: HashMap<i32, ChainContext>,
}

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

#[derive(Debug, Deserialize)]
pub struct ConcentratedLiquidityDex {
    pub amm: Amm,
    pub subgraph_url: String,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub pools_minimum_usd_tvl: f64,
    pub metrom_subgraph_url: String,
    pub concentrated_liquidity_dexes: HashMap<String, ConcentratedLiquidityDex>,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub resolver_endpoint: String,
    pub api: ApiConfig,
    pub chains: HashMap<i32, ChainConfig>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PricedToken {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: f64,
}

impl From<metrom_resolver_client::PricedToken> for PricedToken {
    fn from(token: metrom_resolver_client::PricedToken) -> Self {
        Self {
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
            usd_price: token.usd_price,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvlAndId {
    pub id: UtoipaAmmPoolId,
    pub dex: String,
    pub amm: Amm,
    pub liquidity_type: AmmPoolLiquidityType,
    pub tokens: Vec<UtoipaAddress>,
    pub usd_tvl: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee: Option<f64>,
}

impl From<(AmmPoolId, ResolverAmmPoolWithTvl)> for AmmPoolWithTvlAndId {
    fn from((id, pool): (AmmPoolId, ResolverAmmPoolWithTvl)) -> Self {
        Self {
            id: id.into(),
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| token.address.into())
                .collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvlAndLiquidityAndId {
    pub id: UtoipaAmmPoolId,
    pub dex: String,
    pub amm: Amm,
    pub liquidity_type: AmmPoolLiquidityType,
    pub tokens: Vec<UtoipaAddress>,
    pub usd_tvl: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee: Option<f64>,
    pub liquidity: UtoipaU256,
}

impl From<(AmmPoolId, ResolverAmmPoolWithTvlAndLiquidity)> for AmmPoolWithTvlAndLiquidityAndId {
    fn from((id, pool): (AmmPoolId, ResolverAmmPoolWithTvlAndLiquidity)) -> Self {
        Self {
            id: id.into(),
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| token.address.into())
                .collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
            liquidity: pool.liquidity.into(),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPool {
    pub dex: String,
    pub amm: Amm,
    pub tokens: Vec<UtoipaAddress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd_tvl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub liquidity: Option<UtoipaU256>,
}

impl From<ResolverAmmPoolWithTvlAndLiquidity> for AmmPool {
    fn from(pool: ResolverAmmPoolWithTvlAndLiquidity) -> Self {
        Self {
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| token.address.into())
                .collect(),
            usd_tvl: Some(pool.usd_tvl),
            fee: pool.fee,
            liquidity: Some(pool.liquidity.into()),
        }
    }
}

impl From<ResolverAmmPool> for AmmPool {
    fn from(pool: ResolverAmmPool) -> Self {
        Self {
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| token.address.into())
                .collect(),
            usd_tvl: None,
            fee: pool.fee,
            liquidity: pool.liquidity.map(|liq| UtoipaU256(SerdeU256(liq))),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityBrandWithDebt {
    pub brand: String,
    pub usd_debt: f64,
}

impl From<(String, f64)> for LiquityBrandWithDebt {
    fn from((brand, debt): (String, f64)) -> Self {
        Self {
            brand,
            usd_debt: debt,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2CollateralWithAddress {
    pub address: UtoipaAddress,
    pub tvl: UtoipaU256,
    pub usd_tvl: f64,
    pub minted_debt: f64,
    pub stability_pool_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GmxV1CollateralWithAddress {
    pub address: UtoipaAddress,
    pub tvl: UtoipaU256,
    pub usd_tvl: f64,
}
