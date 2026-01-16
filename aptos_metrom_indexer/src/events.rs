use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_aptos_indexer_sdk::{
    traits::{AptosProcessor, ProcessableTransaction},
    utils::get_normalized_address_string,
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{
    db::BatchDb,
    events::{
        accept_campaign_ownership::handle_accept_campaign_ownership,
        claim_reward::handle_claim_reward, create_points_campaign::handle_create_points_campaign,
        create_rewards_campaign::handle_create_rewards_campaign,
        distribute_reward::handle_distribute_reward, initialize::handle_initialize,
        whitelisted_tokens::handle_set_minimum_token_rate,
    },
};

pub mod accept_campaign_ownership;
pub mod claim_reward;
pub mod create_points_campaign;
pub mod create_rewards_campaign;
pub mod distribute_reward;
pub mod initialize;
pub mod whitelisted_tokens;

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: &'a BatchDb,
    pub chain_adapter_client: &'a ChainAdapterClient,
    pub transaction: &'a ProcessableTransaction,
    pub event_index: usize,
    pub event: &'a Event,
}

pub struct EventsProcessor {
    pub chain_id: i32,
    pub chain_adapter_client: ChainAdapterClient,
    pub metrom_address: Address,
}

impl EventsProcessor {
    fn metrom_event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.metrom_address),
            type_str
        )
    }
}

#[async_trait::async_trait]
impl AptosProcessor<BatchDb> for EventsProcessor {
    async fn process(
        &mut self,
        db: &mut BatchDb,
        transactions: Vec<ProcessableTransaction>,
    ) -> anyhow::Result<()> {
        for transaction in &transactions {
            for (i, event) in transaction.events.iter().enumerate() {
                let event_type = event.type_str.clone();

                let handler_context = EventHandlerContext {
                    db,
                    chain_id: self.chain_id,
                    chain_adapter_client: &self.chain_adapter_client,
                    transaction,
                    event_index: i,
                    event,
                };

                if event_type == self.metrom_event_signature("metrom::Initialize") {
                    handle_initialize(handler_context)
                        .await
                        .context("Could not process initialize event")?;
                } else if event_type == self.metrom_event_signature("metrom::CreateRewardsCampaign")
                {
                    handle_create_rewards_campaign(handler_context)
                        .await
                        .context("Could not process create rewards campaign event")?;
                } else if event_type == self.metrom_event_signature("metrom::CreatePointsCampaign")
                {
                    handle_create_points_campaign(handler_context)
                        .await
                        .context("Could not process create points campaign event")?;
                } else if event_type
                    == self.metrom_event_signature("metrom::SetMinimumRewardTokenRate")
                {
                    handle_set_minimum_token_rate(handler_context, true)
                        .await
                        .context("Could not process set minimum reward token rate event")?;
                } else if event_type
                    == self.metrom_event_signature("metrom::SetMinimumFeeTokenRate")
                {
                    handle_set_minimum_token_rate(handler_context, false)
                        .await
                        .context("Could not process set minimum fee token rate event")?;
                } else if event_type
                    == self.metrom_event_signature("metrom::AcceptCampaignOwnership")
                {
                    handle_accept_campaign_ownership(handler_context)
                        .await
                        .context("Could not process accept campaign ownership event")?;
                } else if event_type == self.metrom_event_signature("metrom::ClaimReward") {
                    handle_claim_reward(handler_context)
                        .await
                        .context("Could not process claim reward event")?;
                } else if event_type == self.metrom_event_signature("metrom::DistributeReward") {
                    handle_distribute_reward(handler_context)
                        .await
                        .context("Could not process distribute reward event")?;
                }
            }
        }

        Ok(())
    }
}
