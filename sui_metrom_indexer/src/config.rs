use metrom_commons::types::address::Address;
use metrom_sui_indexer_sdk::config::DbConfig;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Config {
    pub chain_id: i32,
    pub db: DbConfig,
    pub chain_adapter_url: String,
    pub metrom_package_id: Address,
    pub remote_store_url: Option<String>,
    pub rpc_api_url: Option<String>,
    pub start_checkpoint: Option<u64>,
}
