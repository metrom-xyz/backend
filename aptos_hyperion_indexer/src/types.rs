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

#[derive(Clone)]
pub struct ContextData {
    pub address: Address,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
}

impl ContextData {
    pub fn event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.address),
            type_str
        )
    }
}

#[derive(Deserialize, Clone)]
pub struct AdditionalIndexerConfig {
    pub address: SerdeAddress,
}

#[derive(Deserialize)]
pub struct StaleDataConfig {
    pub cutoff_seconds: u64,
    pub delete_task_schedule: String,
}

#[derive(Deserialize)]
pub struct Config {
    pub chain_adapter_url: String,
    pub db: DbConfig,
    pub health_check_port: u16,
    pub stale_data: StaleDataConfig,
    pub indexers: HashMap<i32, IndexerConfig<AdditionalIndexerConfig>>,
}

#[derive(Deserialize)]
pub struct EventTick {
    pub bits: u32,
}

#[derive(Deserialize)]
pub struct WrappedAddress {
    pub inner: SerdeAddress,
}
