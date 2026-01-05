use std::sync::Arc;

use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_aptos_indexer_sdk::types::ProcessableTransaction;
use metrom_chain_adapter_client::ChainAdapterClient;

use crate::db::Db;

pub mod add_liquidity;
pub mod create_pool;
pub mod create_position;
pub mod remove_liquidity;
pub mod swap;
pub mod swap_after;

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: Db,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub transaction: &'a ProcessableTransaction,
    pub event_index: usize,
    pub event: &'a Event,
}
