use std::{collections::HashMap, net::IpAddr, sync::Arc};

use anyhow::Context;
use metrom_commons::{
    subgraphs::{SerdeU256, amms::TicksAmmSubgraphClient, metrom::MetromSubgraphClient},
    types::{
        address::Address, amm::Amm, amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType, chain_type::ChainType,
    },
};
use metrom_resolver_client::{
    AmmPool as ResolverAmmPool, AmmPoolWithTvl, AmmPoolWithTvlAndLiquidity, ByChainTypeAndId,
    ResolverClient,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::Db;

pub struct ChainContext {
    pub pools_minimum_usd_tvl: f64,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub ticks_amm_subgraph_clients: Arc<HashMap<String, Box<dyn TicksAmmSubgraphClient>>>,
}

pub struct CallContext {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
    pub chain_context: ByChainTypeAndId<ChainContext>,
}

impl CallContext {
    pub fn chain_context_by_type_and_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<&ChainContext> {
        self.chain_context
            .get(&chain_type)
            .with_context(|| format!("No call context available for chain type {chain_type}"))?
            .get(&chain_id)
            .with_context(|| {
                format!(
                    "No call context available for chain type {chain_type} and chain id {chain_id}"
                )
            })
    }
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
    pub r#type: ChainType,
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
pub struct AmmPoolWithTvlAndId {
    /// The pool's id
    pub id: AmmPoolId,
    #[schema(example = "uniswap-v3")]
    /// The pool's dex
    pub dex: String,
    #[schema(example = "uniswap-v3")]
    /// The pool's AMM
    pub amm: Amm,
    #[schema(example = "concentrated")]
    /// The pool's liquidity type
    pub liquidity_type: AmmPoolLiquidityType,
    /// The pool's token addresses
    pub tokens: Vec<Address>,
    /// The pool's USD TVL
    pub usd_tvl: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's fee
    pub fee: Option<f64>,
}

impl From<(AmmPoolId, AmmPoolWithTvl)> for AmmPoolWithTvlAndId {
    fn from((id, pool): (AmmPoolId, AmmPoolWithTvl)) -> Self {
        Self {
            id,
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool.tokens.into_iter().map(|token| token.address).collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvlAndLiquidityAndId {
    /// The pool's id
    pub id: AmmPoolId,
    #[schema(example = "uniswap-v3")]
    /// The pool's dex
    pub dex: String,
    #[schema(example = "uniswap-v3")]
    /// The pool's AMM
    pub amm: Amm,
    #[schema(example = "concentrated")]
    /// The pool's liquidity type
    pub liquidity_type: AmmPoolLiquidityType,
    /// The pool's token addresses
    pub tokens: Vec<Address>,
    /// The pool's USD TVL
    pub usd_tvl: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's fee
    pub fee: Option<f64>,
    #[schema(value_type = String, example = "10000000")]
    /// The pool's liquidity
    pub liquidity: SerdeU256,
}

impl From<(AmmPoolId, AmmPoolWithTvlAndLiquidity)> for AmmPoolWithTvlAndLiquidityAndId {
    fn from((id, pool): (AmmPoolId, AmmPoolWithTvlAndLiquidity)) -> Self {
        Self {
            id,
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool.tokens.into_iter().map(|token| token.address).collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
            liquidity: pool.liquidity.into(),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPool {
    /// The pool's dex
    pub dex: String,
    /// The pool's AMM
    pub amm: Amm,
    /// The pool's token addresses
    pub tokens: Vec<Address>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's USD TVL
    pub usd_tvl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's fee
    pub fee: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, example = "10000000")]
    /// The pool's liquidity
    pub liquidity: Option<SerdeU256>,
}

impl From<AmmPoolWithTvlAndLiquidity> for AmmPool {
    fn from(pool: AmmPoolWithTvlAndLiquidity) -> Self {
        Self {
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool.tokens.into_iter().map(|token| token.address).collect(),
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
            tokens: pool.tokens.into_iter().map(|token| token.address).collect(),
            usd_tvl: None,
            fee: pool.fee,
            liquidity: pool.liquidity.map(|liquidity| liquidity.into()),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2CollateralWithAddress {
    /// The collateral address
    pub address: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
    /// The minted debt
    pub minted_debt: f64,
    /// The stability pool debt
    pub stability_pool_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2CollateralWithoutAddress {
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
    /// The minted debt
    pub minted_debt: f64,
    /// The stability pool debt
    pub stability_pool_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GmxV1CollateralWithAddress {
    /// The collateral address
    pub address: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
}
