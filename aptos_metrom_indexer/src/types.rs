use std::{collections::HashMap, sync::Arc};

use metrom_aptos_indexer_sdk::{types::IndexerConfig, utils::get_normalized_address_string};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::{address::Address, serde::SerdeAddress};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct AdditionalIndexerConfig {
    pub metrom_address: SerdeAddress,
}

#[derive(Clone)]
pub struct ContextData {
    pub metrom_address: Address,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
}

impl ContextData {
    pub fn metrom_event(&self, r#type: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.metrom_address),
            r#type
        )
    }
}

#[derive(Deserialize)]
pub struct Config {
    pub chain_adapter_url: String,
    pub db: DbConfig,
    pub health_check_port: u16,
    pub indexers: HashMap<i32, IndexerConfig<AdditionalIndexerConfig>>,
}
