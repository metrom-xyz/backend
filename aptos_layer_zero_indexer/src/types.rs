use std::collections::HashMap;

use metrom_aptos_indexer_sdk::types::IndexerConfig as AptosIndexerConfig;
use metrom_commons::types::serde::SerdeAddress;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct IndexerConfig {
    pub oft_address: SerdeAddress,
    pub usdc_cctp_address: SerdeAddress,
    pub tracked_assets: HashMap<String, SerdeAddress>,
    #[serde(flatten)]
    pub base: AptosIndexerConfig,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub indexers: HashMap<i32, IndexerConfig>,
}
