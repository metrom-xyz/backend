use std::{collections::HashMap, net::IpAddr};

use metrom_commons::types::address::Address;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct ChainConfig {
    pub start_block: u64,
    pub factory_addresses: Vec<Address>,
    pub nft_position_manager_addresses: Vec<Address>,
    pub alm_factory_address: Address,
    pub alm_core_address: Address,
    pub blocks_interval: u64,
    pub poll_interval_seconds: u64,
    pub campaign_cooldown_seconds: i64,
    pub tick_spacing_to_fee: HashMap<i32, i32>,
}

#[derive(Deserialize)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub db: DbConfig,
    pub chain_adapter_url: String,
    pub hypersync_api_token: String,
    pub max_requests_per_minute: u32,
    pub pool_poll_interval_seconds: u64,
    pub compactor_run_interval_seconds: u64,
    pub stale_task_retention_seconds: i64,
    pub chains: HashMap<i32, ChainConfig>,
}
