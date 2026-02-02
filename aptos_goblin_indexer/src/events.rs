pub mod deposit;
pub mod rewards_to_liquidity;
pub mod vault_created;
pub mod withdraw;

use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event,
    traits::{AptosProcessor, ProcessableTransaction},
    utils::get_event_signature,
};
use metrom_commons::types::address::Address;

use crate::{
    batch_db::BatchDb,
    cache::Cache,
    events::{
        deposit::handle_deposit, rewards_to_liquidity::handle_rewards_to_liquidity,
        vault_created::handle_vault_created, withdraw::handle_withdraw,
    },
};

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: &'a mut BatchDb,
    pub cache: &'a mut Cache,
    pub transaction: &'a ProcessableTransaction,
    pub event: &'a Event,
}

pub struct EventsProcessor {
    chain_id: i32,
    cache: Cache,

    vault_created_event_sig: String,
    vault_deposited_with_pair_event_sig: String,
    vault_deposited_with_pair_event_v2_sig: String,
    vault_deposited_with_single_event_sig: String,
    vault_deposited_with_single_event_v2_sig: String,
    vault_removed_with_pair_event_sig: String,
    vault_removed_with_pair_event_v2_sig: String,
    vault_removed_with_single_event_sig: String,
    vault_removed_with_single_event_v2_sig: String,
    vault_rewards_to_liquidity_event_sig: String,
}

impl EventsProcessor {
    pub fn new(chain_id: i32, goblin_address: Address, cache: Cache) -> Self {
        let vault_created_event_sig =
            get_event_signature(goblin_address, "vaults::VaultCreatedEvent");
        let vault_deposited_with_pair_event_sig =
            get_event_signature(goblin_address, "vaults::VaultDepositedWithPairEvent");
        let vault_deposited_with_pair_event_v2_sig =
            get_event_signature(goblin_address, "vaults::VaultDepositedWithPairEventV2");
        let vault_deposited_with_single_event_sig =
            get_event_signature(goblin_address, "vaults::VaultDepositedWithSingleEvent");
        let vault_deposited_with_single_event_v2_sig =
            get_event_signature(goblin_address, "vaults::VaultDepositedWithSingleEventV2");
        let vault_removed_with_pair_event_sig =
            get_event_signature(goblin_address, "vaults::VaultRemovedWithPairEvent");
        let vault_removed_with_pair_event_v2_sig =
            get_event_signature(goblin_address, "vaults::VaultRemovedWithPairEventV2");
        let vault_removed_with_single_event_sig =
            get_event_signature(goblin_address, "vaults::VaultRemovedWithSingleEvent");
        let vault_removed_with_single_event_v2_sig =
            get_event_signature(goblin_address, "vaults::VaultRemovedWithSingleEventV2");
        let vault_rewards_to_liquidity_event_sig =
            get_event_signature(goblin_address, "vaults::VaultRewardsToLiquidityEvent");

        Self {
            chain_id,
            cache,

            vault_created_event_sig,
            vault_deposited_with_pair_event_sig,
            vault_deposited_with_pair_event_v2_sig,
            vault_deposited_with_single_event_sig,
            vault_deposited_with_single_event_v2_sig,
            vault_removed_with_pair_event_sig,
            vault_removed_with_pair_event_v2_sig,
            vault_removed_with_single_event_sig,
            vault_removed_with_single_event_v2_sig,
            vault_rewards_to_liquidity_event_sig,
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
                    transaction,
                    event,
                };

                processed_events += 1;

                if event_type == self.vault_created_event_sig {
                    handle_vault_created(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process vault created event in transaction {}",
                                transaction.version
                            )
                        })?;
                } else if event_type == self.vault_deposited_with_pair_event_sig
                    || event_type == self.vault_deposited_with_pair_event_v2_sig
                    || event_type == self.vault_deposited_with_single_event_sig
                    || event_type == self.vault_deposited_with_single_event_v2_sig
                {
                    handle_deposit(handler_context).await.with_context(|| {
                        format!(
                            "Could not process depositevent in transaction {}",
                            transaction.version
                        )
                    })?;
                } else if event_type == self.vault_removed_with_pair_event_sig
                    || event_type == self.vault_removed_with_pair_event_v2_sig
                    || event_type == self.vault_removed_with_single_event_sig
                    || event_type == self.vault_removed_with_single_event_v2_sig
                {
                    handle_withdraw(handler_context).await.with_context(|| {
                        format!(
                            "Could not process withdraw event in transaction {}",
                            transaction.version
                        )
                    })?;
                } else if event_type == self.vault_rewards_to_liquidity_event_sig {
                    handle_rewards_to_liquidity(handler_context)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not process rewards to liquidity event in transaction {}",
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
