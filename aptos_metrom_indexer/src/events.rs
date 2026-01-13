use std::sync::Arc;

use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_aptos_indexer_sdk::types::ProcessableTransaction;
use metrom_chain_adapter_client::ChainAdapterClient;

use crate::db::BatchDb;

pub mod accept_campaign_ownership;
pub mod claim_reward;
pub mod create_points_campaign;
pub mod create_rewards_campaign;
pub mod distribute_reward;
pub mod initialize;
pub mod whitelisted_tokens;

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: Arc<BatchDb>,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub transaction: &'a ProcessableTransaction,
    pub event_index: usize,
    pub event: &'a Event,
}
