use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    Object, aptos_indexer_processor_sdk::aptos_protos::transaction::v1::write_set_change::Change,
};
use metrom_commons::types::{
    address::Address,
    serde::{SerdeU64, SerdeU256},
};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct PoolData {
    tick: EventTick,
}

#[derive(Deserialize)]
struct PoolCreationEventData {
    pool_obj: Object,
    metadata_0: Object,
    metadata_1: Object,
    swap_fee_bps: SerdeU64,
    sqrt_price: SerdeU256,
}

pub async fn handle_pool_creation<'a>(
    context: EventHandlerContext<'a>,
    pool_resource_id: &String,
) -> anyhow::Result<()> {
    let event_data: PoolCreationEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for pool creation event")?;

    for (i, change) in context.transaction.changes.iter().enumerate() {
        if let Some(ref change) = change.change
            && let Change::WriteResource(write) = change
            && &write.type_str == pool_resource_id
        {
            let object_id: Address = write.address.parse().with_context(|| {
                format!(
                    "Could not deserialize state change object id in transaction with version {} at index {}",
                    context.transaction.version, i
                )
            })?;

            if object_id == event_data.pool_obj.inner.0 {
                let data: PoolData = serde_json::from_str(&write.data).with_context(|| format!(
                    "Could not deserialize pool change set data in transaction with version {} at index {}",
                    context.transaction.version,
                    i
                ))?;

                let tick: u64 = data.tick.bits.0.try_into().unwrap();

                context
                    .db
                    .create_pool(
                        context.cache,
                        context.chain_id,
                        context.transaction,
                        context.chain_adapter_client,
                        event_data.pool_obj.inner.0,
                        event_data.metadata_0.inner.0,
                        event_data.metadata_1.inner.0,
                        event_data.swap_fee_bps.0,
                        tick as i64,
                        event_data.sqrt_price.0,
                    )
                    .await
                    .context("Could not insert pool entity in the database")?;
            }
        }
    }

    Ok(())
}
