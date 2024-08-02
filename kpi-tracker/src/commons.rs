use std::collections::HashMap;

use metrom_commons::types::{Address, BigUint};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

pub type BaseTokens = HashMap<String, Address>;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub blocks_subgraph: String,
    pub reorg_offset: BigUint,
    pub update_schedule: String,
    pub min_base_token_liquidity_usd: f64,
    pub max_measurements_duration_seconds: u64,
    pub amm_subgraphs: HashMap<String, String>,
    pub base_tokens: BaseTokens,
}
