use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::{Event, WriteSetChange};
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;
use serde::{Deserialize, Serialize};

#[async_trait::async_trait]
pub trait AptosIndexerDb: Clone + Send + Sync + 'static {
    type BatchDb: BatchAptosIndexerDb;

    async fn get_latest_indexed_version(&self, chain_id: i32) -> anyhow::Result<Option<u64>>;

    async fn begin_indexing_batch(&self) -> anyhow::Result<Self::BatchDb>;
}

#[derive(Deserialize)]
pub struct Checkpoint {
    pub version: u64,
    pub timestamp: NaiveDateTime,
}

#[async_trait::async_trait]
pub trait BatchAptosIndexerDb: Send + Sync + 'static {
    async fn commit_indexing_batch(
        &mut self,
        chain_id: i32,
        checkpoint: Checkpoint,
        stale_data_cutoff: Option<NaiveDateTime>,
    ) -> anyhow::Result<u64>;
}

#[derive(Serialize, Deserialize)]
pub struct ProcessableTransaction {
    pub timestamp: NaiveDateTime,
    pub version: u64,
    pub block_number: u64,
    pub sender: Address,
    pub events: Vec<Event>,
    pub changes: Vec<WriteSetChange>,
}

#[async_trait::async_trait]
pub trait AptosProcessor<D: BatchAptosIndexerDb> {
    async fn process(
        &mut self,
        db: &mut D,
        transactions: Vec<ProcessableTransaction>,
    ) -> anyhow::Result<()>;
}
