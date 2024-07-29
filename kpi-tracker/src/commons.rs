use std::{collections::HashMap, net::IpAddr};

use metrom_commons::types::{Address, BigUint};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

pub type BaseTokens = HashMap<String, Address>;

#[derive(Debug, Deserialize, Clone)]
pub struct ChainConfig {
    pub id: BigUint,
    pub amm_subgraphs: Vec<String>,
    pub base_tokens: BaseTokens,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub measurements_schedule: String,
    pub chains: Vec<ChainConfig>,
}
