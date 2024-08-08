use std::collections::HashMap;

use metrom_commons::types::{Address, BigUint};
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

pub type BaseTokens = HashMap<String, Address>;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub blocks_subgraph: String,
    pub reorg_offset: BigUint,
    pub update_schedule: String,
    pub min_base_token_liquidity_usd: f64,
    pub amms: HashMap<String, AmmConfig>,
    pub base_tokens: BaseTokens,
}
