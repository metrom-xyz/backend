use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event,
    traits::{AptosProcessor, ProcessableTransaction},
    utils::get_event_signature,
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{
    batch_db::BatchDb,
    cache::Cache,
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
    pub cache: &'a mut Cache,
    pub chain_adapter_client: &'a ChainAdapterClient,
    pub transaction: &'a ProcessableTransaction,
    pub event: &'a Event,
}

pub struct EventsProcessor {
    chain_id: i32,
    chain_adapter_client: ChainAdapterClient,
    cache: Cache,

    create_pool_event_sig: String,
    create_position_event_sig: String,
    add_liquidity_event_sig: String,
    remove_liquidity_event_sig: String,
    swap_event_sig: String,
}

impl EventsProcessor {
    pub fn new(
        chain_id: i32,
        hyperion_address: Address,
        chain_adapter_client: ChainAdapterClient,
        cache: Cache,
    ) -> Self {
        let create_pool_event_sig = get_event_signature(hyperion_address, "pool_v3::CreatePool");
        let create_position_event_sig =
            get_event_signature(hyperion_address, "position_v3::CreatePosition");
        let add_liquidity_event_sig =
            get_event_signature(hyperion_address, "pool_v3::AddLiquidity");
        let remove_liquidity_event_sig =
            get_event_signature(hyperion_address, "pool_v3::RemoveLiquidity");
        let swap_event_sig = get_event_signature(hyperion_address, "pool_v3::SwapEventV3");

        Self {
            chain_id,
            chain_adapter_client,
            cache,

            create_pool_event_sig,
            create_position_event_sig,
            add_liquidity_event_sig,
            remove_liquidity_event_sig,
            swap_event_sig,
        }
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
            db.on_processing_transaction(&mut self.cache, self.chain_id, transaction)
                .await
                .context("Could not signal transaction processing to batch database")?;

            for event in &transaction.events {
                let event_type = event.type_str.clone();

                let handler_context = EventHandlerContext {
                    db,
                    cache: &mut self.cache,
                    chain_id: self.chain_id,
                    chain_adapter_client: &self.chain_adapter_client,
                    transaction,
                    event,
                };

                processed_events += 1;

                if event_type.starts_with(&self.create_pool_event_sig) {
                    handle_create_pool(handler_context).await.with_context(|| {
                        format!(
                            "Could not process create pool event in transaction {}",
                            transaction.version
                        )
                    })?;
                } else if event_type.starts_with(&self.create_position_event_sig) {
                    handle_create_position(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process create position event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.add_liquidity_event_sig) {
                    handle_add_liquidity(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process add liquidity event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.remove_liquidity_event_sig) {
                    handle_remove_liquidity(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process remove liquidity event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.swap_event_sig) {
                    handle_swap(handler_context).await.with_context(|| {
                        format!(
                            "Could not process swap event in transaction {}",
                            transaction.version
                        )
                    })?;
                } else {
                    processed_events -= 1;
                }
            }

            handle_state_changes(self.chain_id, db, &mut self.cache, transaction)
                .await
                .with_context(|| {
                    format!(
                        "Could not process state changes in transaction {}",
                        transaction.version
                    )
                })?;
        }

        if let Some(transaction) = transactions.last() {
            db.on_non_empty_batch_processed(&mut self.cache, self.chain_id, transaction)
                .await
                .context("Could not signal batch processed to batch database")?;
        }

        let cache_hits = self.cache.hits();
        let cache_entities_stored = self.cache.entities_stored();

        self.cache.clean_and_reset_hits();

        if processed_events > 0 {
            tracing::info!(
                "Processed {processed_events} events in batch ({cache_hits} cache hits, {cache_entities_stored} entities in cache)"
            );
        }

        Ok(())
    }
}
