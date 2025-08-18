use std::collections::HashMap;

use aptos_indexer_processor_sdk::aptos_indexer_transaction_stream::TransactionStreamConfig;
use metrom_commons::types::serde::SerdeB256;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct Config {
    pub chain_adapter_url: String,
    pub db: DbConfig,
    pub health_check_port: u16,
    pub indexers: HashMap<String, TransactionStreamConfig>,
}

#[derive(Deserialize)]
pub struct Optional32Bytes {
    pub vec: Vec<SerdeB256>,
}
