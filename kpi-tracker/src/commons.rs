use std::collections::HashMap;

use metrom_commons::types::{Address, BigDecimal, BigUint};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AmmConfig {
    pub subgraph_url: String,
    pub fee_unit: BigUint,
}

#[derive(Debug, Deserialize, Eq, PartialEq)]
pub struct BaseToken {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
}

pub type BaseTokens = HashMap<String, BaseToken>;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub chain_id: BigUint,
    pub update_schedule: String,
    pub min_base_token_liquidity_usd: f64,
    pub max_measurements_range_seconds: u32,
    pub rpc_url: String,
    pub amms: HashMap<String, AmmConfig>,
    pub base_tokens: BaseTokens,
}

pub struct SubgraphFetchedToken {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
    pub tvl: BigDecimal,
    pub price: BigDecimal,
}

pub struct SubgraphFetchedPool {
    pub address: Address,
    pub token0: SubgraphFetchedToken,
    pub token1: SubgraphFetchedToken,
    pub fee: BigDecimal,
}
