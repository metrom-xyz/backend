use std::sync::Arc;

use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::TransactionStreamConfig, aptos_protos::transaction::v1::Event,
};
use chrono::NaiveDateTime;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::{address::Address, serde::SerdeB256};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct IndexerConfig<A: Clone> {
    #[serde(flatten)]
    pub base: TransactionStreamConfig,
    #[serde(flatten)]
    pub additional_context_data: A,
}

#[async_trait::async_trait]
pub trait AptosIndexerDb: Clone + Send + Sync + 'static {
    async fn get_latest_indexed_version(&self, chain_id: i32) -> anyhow::Result<Option<u64>>;

    async fn update_checkpoint(
        &self,
        chain_id: i32,
        last_success_version: u64,
        last_transaction_timestamp: Option<NaiveDateTime>,
    ) -> anyhow::Result<()>;
}

pub struct ProcessableTransaction {
    pub timestamp: NaiveDateTime,
    pub version: u64,
    pub block_number: u64,
    pub sender: Address,
    pub events: Vec<Event>,
}

pub struct EventHandlerContext<D: AptosIndexerDb, A> {
    pub chain_id: i32,
    pub db: D,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub data: A,
    pub transactions: Vec<ProcessableTransaction>,
}

#[derive(Deserialize)]
pub struct Optional32Bytes {
    pub vec: Vec<SerdeB256>,
}
