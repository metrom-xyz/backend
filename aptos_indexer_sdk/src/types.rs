use std::sync::Arc;

use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::TransactionStreamConfig,
    aptos_protos::transaction::v1::{Event, WriteSetChange},
};
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, serde::SerdeB256};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct IndexerConfig<A: Clone> {
    #[serde(flatten)]
    pub base: TransactionStreamConfig,
    #[serde(flatten)]
    pub additional_context_data: A,
    pub node_api_url: String,
    pub stale_data_cutoff_seconds: Option<u64>,
}

#[derive(Deserialize)]
pub struct Checkpoint {
    pub version: u64,
    pub timestamp: NaiveDateTime,
}

#[async_trait::async_trait]
pub trait AptosIndexerDb: Clone + Send + Sync + 'static {
    type BatchDb: BatchAptosIndexerDb;

    async fn get_latest_indexed_version(&self, chain_id: i32) -> anyhow::Result<Option<u64>>;

    async fn begin_indexing_batch(&self) -> anyhow::Result<Self::BatchDb>;
}

#[async_trait::async_trait]
pub trait BatchAptosIndexerDb: Send + Sync + 'static {
    async fn commit_indexing_batch(
        &self,
        chain_id: i32,
        checkpoint: Checkpoint,
        stale_data_cutoff: Option<NaiveDateTime>,
    ) -> anyhow::Result<u64>;
}

pub struct ProcessableTransaction {
    pub timestamp: NaiveDateTime,
    pub version: u64,
    pub block_number: u64,
    pub sender: Address,
    pub events: Vec<Event>,
    pub changes: Vec<WriteSetChange>,
}

pub struct EventHandlerContext<D: BatchAptosIndexerDb, A> {
    pub chain_id: i32,
    pub db: Arc<D>,
    pub data: A,
    pub transactions: Vec<ProcessableTransaction>,
}

#[derive(Deserialize)]
pub struct Optional32Bytes {
    pub vec: Vec<SerdeB256>,
}
