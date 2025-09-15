use std::{collections::HashMap, sync::Arc};

use aptos_indexer_processor_sdk::aptos_indexer_transaction_stream::TransactionStreamConfig;
use metrom_chain_adapter_client::ChainAdapterClient;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Clone)]
pub struct ContextData {
    pub chain_adapter_client: Arc<ChainAdapterClient>,
}

#[derive(Deserialize)]
pub struct Config {
    pub chain_adapter_url: String,
    pub db: DbConfig,
    pub health_check_port: u16,
    pub indexers: HashMap<i32, TransactionStreamConfig>,
}
