use alloy::primitives::{Address, U256};
use metrom_commons::{
    subgraphs::SerdeU256,
    types::{amm::Amm, amm_pool_liquidity_type::AmmPoolLiquidityType},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TokenWithAddress {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AmmPool {
    pub dex: String,
    pub amm: Amm,
    pub liquidity_type: AmmPoolLiquidityType,
    pub tokens: Vec<TokenWithAddress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd_tvl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub liquidity: Option<U256>,
}

impl AmmPool {
    pub fn supports_weighting(&self) -> bool {
        match self.amm {
            Amm::AlgebraIntegral | Amm::UniswapV3 | Amm::PancakeV3 => true,
            Amm::Velodrome => self.liquidity_type == AmmPoolLiquidityType::Concentrated,
            _ => false,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2Collateral {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: SerdeU256,
    pub usd_tvl: f64,
    pub usd_price: f64,
    pub minted_debt: f64,
    pub stability_pool_debt: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GmxV1Collateral {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: U256,
    pub usd_tvl: f64,
    pub usd_price: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResolveTokensQuery {
    pub with_usd_prices: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResolveAmmPoolsQuery {
    pub with_usd_tvls: Option<bool>,
    pub with_liquidity: Option<bool>,
}
