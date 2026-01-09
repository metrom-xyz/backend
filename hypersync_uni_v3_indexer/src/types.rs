use metrom_commons::types::address::Address;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct Config {
    pub chain_adapter_endpoint: String,
    pub db: DbConfig,
    pub api_token: String,
    pub chain_id: i32,
    pub start_block: u64,
    pub factory_address: String,
    pub nft_position_manager_address: Address,
    pub blocks_interval: u64,
}
