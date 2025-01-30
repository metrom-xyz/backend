use alloy::primitives::Address;
use metrom_commons::{subgraphs::SerdeU256, types::amm::Amm};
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
    pub tokens: Vec<TokenWithAddress>,
    pub fee: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvl {
    pub dex: String,
    pub amm: Amm,
    pub tokens: Vec<TokenWithAddress>,
    pub fee: Option<f64>,
    pub usd_tvl: Option<f64>,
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
