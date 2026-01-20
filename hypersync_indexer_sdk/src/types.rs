use metrom_commons::types::address::Address;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "camelCase")]
pub enum IndexingSource {
    Static { address: Address },
    Dynamic,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
pub struct IndexingStage {
    pub sources: Vec<IndexingSource>,
    pub event_signatures: Vec<String>,
}

#[derive(Deserialize)]
pub struct StaleDataConfig {
    pub cutoff_seconds: u64,
    pub run_every_seconds: u64,
}

#[derive(Deserialize)]
pub struct IndexerConfig {
    pub rpc_url: String,
    pub start_block: u64,
    pub blocks_interval: u64,
    pub poll_interval_seconds: u64,
    pub stale_data: Option<StaleDataConfig>,
    pub stages: Vec<IndexingStage>,
}
