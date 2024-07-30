use std::collections::HashMap;

use metrom_commons::types::Address;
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
    pub tokens_and_pools_schedule: String,
    pub tvl_measurements_schedule: String,
    pub amm_subgraphs: HashMap<String, String>,
    pub base_tokens: BaseTokens,
}
