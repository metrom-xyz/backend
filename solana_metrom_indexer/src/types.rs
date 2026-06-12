use std::collections::HashMap;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub rpc_url: String,
    pub start_slot: u64,
    pub max_rps: u32,
    pub poll_interval_seconds: u64,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub chain_adapter_url: String,
    pub chains: HashMap<i32, ChainConfig>,
}
