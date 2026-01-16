use std::collections::HashMap;

use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::{Event, write_set_change::Change};
use metrom_aptos_indexer_sdk::{
    traits::{AptosProcessor, ProcessableTransaction},
    utils::get_normalized_address_string,
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{
    ObjectCoreData,
    db::BatchDb,
    events::{
        add_liquidity::handle_add_liquidity, create_pool::handle_create_pool,
        create_position::handle_create_position, remove_liquidity::handle_remove_liquidity,
        swap::handle_swap,
    },
};

pub mod add_liquidity;
pub mod create_pool;
pub mod create_position;
pub mod remove_liquidity;
pub mod swap;

pub struct EventHandlerContext<'a> {
    pub chain_id: i32,
    pub db: &'a BatchDb,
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

            let mut object_id_to_owners: HashMap<Address, Address> = HashMap::new();
            for (i, change) in transaction.changes.iter().enumerate() {
                if let Some(ref change) = change.change
                    && let Change::WriteResource(write) = change
                    && write.type_str == "0x1::object::ObjectCore"
                {
                    let object_id: Address = write.address.parse().with_context(|| format!(
                                "Could not deserialize object id in transaction with version {} at index {}",
                                transaction.version,
                                i
                            ))?;
                    let data: ObjectCoreData = serde_json::from_str(&write.data).with_context(|| format!(
                                "Could not deserialize object core change set data in transaction with version {} at index {}",
                                transaction.version,
                                i
                            ))?;
                    object_id_to_owners.insert(object_id, data.owner.0);
                }
            }

            db.update_position_owners(self.chain_id, transaction, object_id_to_owners)
                .await
                .with_context(|| {
                    format!(
                        "Could not update position owners in chain with id {}",
                        self.chain_id
                    )
                })?;
        }

        if processed_events > 0 {
            tracing::info!("Processed {processed_events} events in batch");
        }

        Ok(())
    }
}
