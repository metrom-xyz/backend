use std::{collections::HashMap, net::IpAddr};

use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct RpcEndpoint {
    pub url: String,
    pub max_rps: u32,
}

#[derive(Deserialize, Clone)]
pub struct RpcConfig {
    pub bootstrap: RpcEndpoint,
    pub datasource: RpcEndpoint,
}

#[derive(Deserialize, Clone)]
pub struct ChainConfig {
    pub rpc: RpcConfig,
    pub poll_interval_seconds: u64,
}

#[derive(Deserialize)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub db: DbConfig,
    pub chain_adapter_url: String,
    pub pool_poll_interval_seconds: u64,
    pub campaign_cooldown_seconds: i64,
    pub index_lead_seconds: i64,
    pub owner_refresh_interval_seconds: u64,
    pub chains: HashMap<i32, ChainConfig>,
}
