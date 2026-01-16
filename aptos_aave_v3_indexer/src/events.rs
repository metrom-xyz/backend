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
        burn::handle_burn, mint::handle_mint, reserve_data_updated::handle_reserve_data_updated,
        reserve_initialized::handle_reserve_initialized, transfer::handle_transfer,
    },
};

pub mod burn;
pub mod mint;
pub mod reserve_data_updated;
pub mod reserve_initialized;
pub mod transfer;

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
    pub pool_address: Address,
    pub chain_adapter_client: ChainAdapterClient,
}

impl EventsProcessor {
    fn pool_event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.pool_address),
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

                if event_type == self.pool_event_signature("pool_token_logic::ReserveInitialized") {
                    handle_reserve_initialized(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process reserve initialization event on transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type == self.pool_event_signature("pool_logic::ReserveDataUpdated")
                {
                    handle_reserve_data_updated(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process reserve data update event on transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type == self.pool_event_signature("token_base::Mint") {
                    handle_mint(handler_context).await.with_context(|| {
                        format!(
                            "Could not process mint event on transaction {}",
                            transaction.version
                        )
                    })?;
                } else if event_type == self.pool_event_signature("token_base::Burn") {
                    handle_burn(handler_context).await.with_context(|| {
                        format!(
                            "Could not process burn event on transaction {}",
                            transaction.version
                        )
                    })?;
                } else if event_type == self.pool_event_signature("token_base::Transfer") {
                    handle_transfer(handler_context).await.with_context(|| {
                        format!(
                            "Could not process transfer event on transaction {}",
                            transaction.version
                        )
                    })?;
                }
            }
        }

        Ok(())
    }
}
