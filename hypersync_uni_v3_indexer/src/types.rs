use std::collections::HashMap;

use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::types::IndexerConfig as HyperSyncIndexerConfig;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct IndexerConfig {
    #[serde(flatten)]
    pub base: HyperSyncIndexerConfig,
    pub nft_position_manager_address: Address,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub hypersync_api_token: String,
    pub chains: HashMap<i32, IndexerConfig>,
}
