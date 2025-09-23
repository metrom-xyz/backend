use std::collections::HashMap;

use metrom_aptos_indexer_sdk::{types::IndexerConfig, utils::get_normalized_address_string};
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
    pub oft_address: Address,
    pub usdc_cctp_address: Address,
    pub tracked_assets: HashMap<String, Address>,
}

impl ContextData {
    pub fn oft_event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.oft_address),
            type_str
        )
    }

    pub fn usdc_cctp_event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.usdc_cctp_address),
            type_str
        )
    }
}

#[derive(Deserialize, Clone)]
pub struct AdditionalIndexerConfig {
    pub oft_address: SerdeAddress,
    pub usdc_cctp_address: SerdeAddress,
    pub tracked_assets: HashMap<String, SerdeAddress>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub health_check_port: u16,
    pub indexers: HashMap<i32, IndexerConfig<AdditionalIndexerConfig>>,
}
