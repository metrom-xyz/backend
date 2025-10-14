use std::{net::IpAddr, sync::Arc};

use anyhow::Context;
use metrom_commons::types::{
    ByChainTypeAndId, address::Address, amm::Amm, amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType, chain_type::ChainType, serde::SerdeU256,
};
use metrom_data_sources::registry::{DataSourceConfig, DataSourcesRegistry};
use metrom_resolver_client::{
    AmmPool as ResolverAmmPool, AmmPoolWithTvlAndLiquidity, ResolverClient,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::db::Db;

pub struct ChainContext {
    pub pools_minimum_usd_tvl: f64,
    pub data_sources: Arc<DataSourcesRegistry>,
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

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

#[derive(Deserialize)]
pub struct SchedulesConfig {
    pub refresh_apr_data: String,
}

#[derive(Deserialize)]
pub struct DataSourcesConfig {
    pub metrom: DataSourceConfig,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub pools_minimum_usd_tvl: f64,
    pub data_sources: DataSourcesConfig,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub resolver_endpoint: String,
    pub api: ApiConfig,
    pub schedules: SchedulesConfig,
    pub chains: ByChainTypeAndId<ChainConfig>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PricedTokenWithTotalSupplyWithoutAddress {
    /// Number of decimals the token uses
    pub decimals: i32,
    /// The symbol of the token
    pub symbol: String,
    /// The name of the token
    pub name: String,
    /// The USD price of the token
    pub usd_price: f64,
    #[schema(value_type = String, example = "100288918")]
    /// The total supply of the token
    pub total_supply: SerdeU256,
    /// The USD total supply of the token
    pub usd_total_supply: f64,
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

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3CollateralWithAddress {
    /// The collateral address
    pub address: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral supply
    pub supply: SerdeU256,
    /// The collateral USD supply
    pub usd_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral net supply
    pub net_supply: SerdeU256,
    /// The collateral USD net supply
    pub usd_net_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral debt
    pub debt: SerdeU256,
    /// The collateral USD debt
    pub usd_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3CollateralWithoutAddress {
    #[schema(value_type = String, example = "10000000")]
    /// The collateral supply
    pub supply: SerdeU256,
    /// The collateral USD supply
    pub usd_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral net supply
    pub net_supply: SerdeU256,
    /// The collateral USD net supply
    pub usd_net_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral debt
    pub debt: SerdeU256,
    /// The collateral USD debt
    pub usd_debt: f64,
}
