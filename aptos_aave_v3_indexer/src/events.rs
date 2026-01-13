use std::sync::Arc;

use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_aptos_indexer_sdk::types::ProcessableTransaction;
use metrom_chain_adapter_client::ChainAdapterClient;

use crate::db::BatchDb;

pub mod burn;
pub mod mint;
pub mod reserve_data_updated;
pub mod reserve_initialized;
pub mod transfer;

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: Arc<BatchDb>,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub transaction: &'a ProcessableTransaction,
    pub event_index: usize,
    pub event: &'a Event,
}
