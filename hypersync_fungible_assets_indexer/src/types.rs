use std::{collections::HashMap, net::IpAddr};

use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct ChainConfig {
    pub blocks_interval: u64,
    pub poll_interval_seconds: u64,
    pub campaign_cooldown_seconds: i64,
}

#[derive(Deserialize)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub db: DbConfig,
    pub hypersync_api_token: String,
    pub max_requests_per_minute: u32,
    pub pool_poll_interval_seconds: u64,
    pub compactor_run_interval_seconds: u64,
    pub chains: HashMap<i32, ChainConfig>,
}
