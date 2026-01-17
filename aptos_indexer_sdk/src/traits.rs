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

#[async_trait::async_trait]
pub trait BatchAptosIndexerDb: Send + Sync + 'static {
    async fn update_checkpointing(
        &mut self,
        chain_id: i32,
        tx_version: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()>;

    async fn delete_stale_data(
        &mut self,
        chain_id: i32,
        cutoff: NaiveDateTime,
    ) -> anyhow::Result<u64>;

    async fn commit(&mut self) -> anyhow::Result<()>;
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
