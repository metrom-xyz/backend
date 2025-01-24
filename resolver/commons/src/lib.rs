use std::{collections::HashMap, num::ParseIntError};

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
    pub debt: f64,
}

pub fn convert_map_keys_to_i32<T>(
    map: HashMap<String, T>,
) -> Result<HashMap<i32, T>, ParseIntError> {
    let mut out = HashMap::new();
    for (key, value) in map.into_iter() {
        out.insert(key.parse::<i32>()?, value);
    }
    Ok(out)
}

pub fn convert_map_keys_to_string<T>(map: HashMap<i32, T>) -> HashMap<String, T> {
    let mut out = HashMap::new();
    for (key, value) in map.into_iter() {
        out.insert(key.to_string(), value);
    }
    out
}
