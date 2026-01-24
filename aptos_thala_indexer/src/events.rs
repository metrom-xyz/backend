pub mod increase_liquidity;
pub mod new_position;
pub mod pool_creation;
pub mod remove_liquidity;
pub mod swap;

use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event,
    traits::{AptosProcessor, ProcessableTransaction},
    utils::{get_event_signature, get_resource_signature},
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{
    batch_db::BatchDb,
    cache::Cache,
    events::{
        increase_liquidity::handle_increase_liquidity, new_position::handle_new_position,
        pool_creation::handle_pool_creation, remove_liquidity::handle_remove_liquidity,
        swap::handle_swap,
    },
};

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

    pool_resource_id: String,
    position_resource_id: String,

    pool_creation_event_sig: String,
    new_position_event_sig: String,
    increase_liquidity_event_sig: String,
    remove_liquidity_event_sig: String,
    swap_event_sig: String,
}

impl EventsProcessor {
    pub fn new(
        chain_id: i32,
        thala_cl_address: Address,
        chain_adapter_client: ChainAdapterClient,
        cache: Cache,
    ) -> Self {
        let pool_resource_id = get_resource_signature(thala_cl_address, "pool::Pool");
        let position_resource_id = get_resource_signature(thala_cl_address, "pool::Position");

        let pool_creation_event_sig =
            get_event_signature(thala_cl_address, "pool::PoolCreationEvent");
        let new_position_event_sig =
            get_event_signature(thala_cl_address, "pool::NewPositionEvent");
        let increase_liquidity_event_sig =
            get_event_signature(thala_cl_address, "pool::IncreaseLiquidityEvent");
        let remove_liquidity_event_sig =
            get_event_signature(thala_cl_address, "pool::RemoveLiquidityEvent");
        let swap_event_sig = get_event_signature(thala_cl_address, "pool::SwapEvent");

        Self {
            chain_id,
            chain_adapter_client,
            cache,

            pool_resource_id,
            position_resource_id,

            pool_creation_event_sig,
            new_position_event_sig,
            increase_liquidity_event_sig,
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

                if event_type.starts_with(&self.pool_creation_event_sig) {
                    handle_pool_creation(handler_context, &self.pool_resource_id)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process pool creation event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.new_position_event_sig) {
                    handle_new_position(handler_context, &self.position_resource_id)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process increase liquidity event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type.starts_with(&self.increase_liquidity_event_sig) {
                    handle_increase_liquidity(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process increase liquidity event in transaction {}",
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
                    handle_swap(handler_context, &self.pool_resource_id)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process swap event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else {
                    processed_events -= 1;
                }
            }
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
