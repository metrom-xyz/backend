use std::collections::HashMap;

use metrom_aptos_indexer_sdk::types::IndexerConfig as AptosIndexerConfig;
use metrom_commons::types::{address::Address, serde::SerdeAddress};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct IndexerConfig {
    pub hyperion_address: Address,
    #[serde(flatten)]
    pub base: AptosIndexerConfig,
}

#[derive(Deserialize)]
pub struct Config {
    pub chain_adapter_url: String,
    pub db: DbConfig,
    pub indexers: HashMap<i32, IndexerConfig>,
}

#[derive(Deserialize)]
pub struct EventTick {
    pub bits: u32,
}

#[derive(Deserialize)]
pub struct WrappedAddress {
    pub inner: SerdeAddress,
}
