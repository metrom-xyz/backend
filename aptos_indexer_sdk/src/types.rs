use aptos_indexer_processor_sdk::aptos_indexer_transaction_stream::TransactionStreamConfig;
use metrom_commons::types::serde::{SerdeAddress, SerdeB256};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum EventsCacheConfig {
    Filesystem { path: String },
}

#[derive(Deserialize)]
pub struct StaleDataConfig {
    pub cutoff_seconds: u64,
    pub run_every_seconds: u64,
}

#[derive(Deserialize)]
pub struct IndexerConfig {
    #[serde(flatten)]
    pub base: TransactionStreamConfig,
    pub node_api_url: String,
    pub events_cache: Option<EventsCacheConfig>,
    pub stale_data: Option<StaleDataConfig>,
}

#[derive(Deserialize)]
pub struct Optional32Bytes {
    pub vec: Vec<SerdeB256>,
}

#[derive(Deserialize)]
pub struct Object {
    pub inner: SerdeAddress,
}

