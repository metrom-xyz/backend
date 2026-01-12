use std::collections::HashMap;

use metrom_commons::types::address::Address;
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
    pub start_block: u64,
    pub factory_address: Address,
    pub nft_position_manager_address: Address,
    pub indexing_blocks_interval: u64,
    pub poll_interval_seconds: u64,
    pub stale_data_cutoff_seconds: u64,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub evm_chain_adapter_endpoint: String,
    pub hypersync_api_token: String,
    pub chains: HashMap<i32, ChainConfig>,
}
