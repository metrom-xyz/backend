use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_aptos_indexer_sdk::{
    traits::{AptosProcessor, ProcessableTransaction},
    utils::get_normalized_address_string,
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{
    batch_db::BatchDb,
    events::{
        add_liquidity::handle_add_liquidity, create_pool::handle_create_pool,
        create_position::handle_create_position, remove_liquidity::handle_remove_liquidity,
        state_change::handle_state_changes, swap::handle_swap,
    },
};

pub mod add_liquidity;
pub mod create_pool;
pub mod create_position;
pub mod remove_liquidity;
pub mod state_change;
pub mod swap;

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: &'a mut BatchDb,
    pub chain_adapter_client: &'a ChainAdapterClient,
    pub transaction: &'a ProcessableTransaction,
    pub event: &'a Event,
}

pub struct EventsProcessor {
    pub chain_id: i32,
    pub hyperion_address: Address,
    pub chain_adapter_client: ChainAdapterClient,
}

impl EventsProcessor {
    fn event_signature(&self, type_str: &str) -> String {
        format!(
            "{}::{}",
            get_normalized_address_string(&self.hyperion_address),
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
        let mut processed_events = 0usize;

        for transaction in &transactions {
            db.on_processing_transaction(self.chain_id, transaction)
                .await
                .context("Could not signal transaction processing to batch database")?;

            for event in &transaction.events {
                let event_type = event.type_str.clone();

                let handler_context = EventHandlerContext {
                    db,
                    chain_id: self.chain_id,
                    chain_adapter_client: &self.chain_adapter_client,
                    transaction,
                    event,
                };

                if event_type.starts_with(&self.event_signature("pool_v3::CreatePool")) {
                    handle_create_pool(handler_context).await.with_context(|| {
                        format!(
                            "Could not process create pool event in transaction {}",
                            transaction.version
                        )
                    })?;
                } else if event_type
                    .starts_with(&self.event_signature("position_v3::CreatePosition"))
                {
                    handle_create_position(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process create position event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.event_signature("pool_v3::AddLiquidity")) {
                    handle_add_liquidity(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process add liquidity event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.event_signature("pool_v3::RemoveLiquidity"))
                {
                    handle_remove_liquidity(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process remove liquidity event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.event_signature("pool_v3::SwapEventV3")) {
                    handle_swap(handler_context).await.with_context(|| {
                        format!(
                            "Could not process swap event in transaction {}",
                            transaction.version
                        )
                    })?;
                }

                processed_events += 1;
            }

            handle_state_changes(self.chain_id, db, &transaction)
                .await
                .with_context(|| {
                    format!(
                        "Could not process state changes in transaction {}",
                        transaction.version
                    )
                })?;
        }

        if let Some(transaction) = transactions.last() {
            db.on_non_empty_batch_processed(self.chain_id, transaction)
                .await
                .context("Could not signal batch processed to batch database")?;
        }

        if processed_events > 0 {
            tracing::info!("Processed {processed_events} events in batch");
        }

        Ok(())
    }
}
