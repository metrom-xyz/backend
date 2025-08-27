use std::sync::Arc;

use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::{EntryFunctionPayload, Event};
use chrono::NaiveDateTime;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::{address::Address, serde::SerdeB256};
use serde::Deserialize;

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
    pub payload: EntryFunctionPayload,
    pub events: Vec<Event>,
}

impl ProcessableTransaction {
    pub fn contract_address(&self) -> anyhow::Result<Address> {
        self.payload
            .entry_function_id_str
            .split("::")
            .next()
            .context("Could not extract contract address from entry function id string")?
            .parse()
            .context("Could not parse contract address")
    }
}

pub struct EventHandlerContext<D: AptosIndexerDb> {
    pub chain_id: i32,
    pub db: D,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub transactions: Vec<ProcessableTransaction>,
}

#[derive(Deserialize)]
pub struct Optional32Bytes {
    pub vec: Vec<SerdeB256>,
}
