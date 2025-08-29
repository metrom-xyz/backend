use std::collections::HashMap;

use metrom_aptos_indexer_sdk::types::IndexerConfig;
use metrom_commons::types::{address::Address, serde::SerdeAddress};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Clone)]
pub struct ContextData {
    pub pool_address: Address,
}

impl ContextData {
    pub fn pool_event_signature(&self, type_str: &str) -> String {
        format!("{}::{}", self.pool_address, type_str)
    }
}

#[derive(Deserialize, Clone)]
pub struct AdditionalIndexerConfig {
    pub pool_address: SerdeAddress,
}

#[derive(Deserialize)]
pub struct Config {
    pub chain_adapter_url: String,
    pub db: DbConfig,
    pub health_check_port: u16,
    pub indexers: HashMap<String, IndexerConfig<AdditionalIndexerConfig>>,
}
