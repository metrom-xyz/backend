use std::sync::Arc;

use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::{
    EntryFunctionPayload, Event, Transaction,
};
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
    pub db: Db,
    pub chain_id: i32,
    pub chain_adapter_client: Arc<ChainAdapterClient>,
    pub transaction: &'a Transaction,
    pub payload: &'a EntryFunctionPayload,
    pub event_index: usize,
    pub event: &'a Event,
}

impl<'a> EventHandlerContext<'a> {
    pub fn metrom_address(&self) -> anyhow::Result<Address> {
        self.payload
            .entry_function_id_str
            .split("::")
            .next()
            .context("Could not extract Metrom contract address from entry function id string")?
            .parse()
            .context("Could not parse Metrom address")
    }
}
