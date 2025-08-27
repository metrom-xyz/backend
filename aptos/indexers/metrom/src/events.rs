use std::sync::Arc;

use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_aptos_indexer_sdk::types::ProcessableTransaction;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::db::Db;

pub mod accept_campaign_ownership;
pub mod claim_reward;
pub mod create_points_campaign;
pub mod create_rewards_campaign;
pub mod distribute_reward;
pub mod initialize;
pub mod whitelisted_tokens;

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: Db,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub transaction: &'a ProcessableTransaction,
    pub event_index: usize,
    pub event: &'a Event,
}

impl<'a> EventHandlerContext<'a> {
    pub fn metrom_address(&self) -> anyhow::Result<Address> {
        self.transaction
            .contract_address()
            .context("Could not extract Metrom contract address from entry function id string")
    }
}
