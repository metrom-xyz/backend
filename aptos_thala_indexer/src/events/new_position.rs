use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    Object, aptos_indexer_processor_sdk::aptos_protos::transaction::v1::write_set_change::Change,
};
use metrom_commons::types::{address::Address, serde::SerdeAddress};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Debug, Deserialize)]
struct PositionData {
    tick_lower: EventTick,
    tick_upper: EventTick,
}

#[derive(Deserialize)]
struct NewPositionEventData {
    pool_obj: Object,
    token_obj: Object,
    recipient: SerdeAddress,
}

pub async fn handle_new_position<'a>(
    context: EventHandlerContext<'a>,
    position_resource_id: &String,
) -> anyhow::Result<()> {
    let event_data: NewPositionEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for new position event")?;

    for (i, change) in context.transaction.changes.iter().enumerate() {
        if let Some(ref change) = change.change
            && let Change::WriteResource(write) = change
            && &write.type_str == position_resource_id
        {
            let object_id: Address = write.address.parse().with_context(|| {
                format!(
                    "Could not deserialize state change object id in transaction with version {} at index {}",
                    context.transaction.version, i
                )
            })?;

            if object_id == event_data.token_obj.inner.0 {
                let data: PositionData = serde_json::from_str(&write.data).with_context(|| format!(
                    "Could not deserialize position change set data in transaction with version {} at index {}",
                    context.transaction.version,
                    i
                ))?;

                let lower_tick: u64 = data.tick_lower.bits.0.try_into().unwrap();
                let upper_tick: u64 = data.tick_upper.bits.0.try_into().unwrap();

                context
                    .db
                    .create_position(
                        context.cache,
                        context.chain_id,
                        context.transaction,
                        event_data.pool_obj.inner.0,
                        event_data.token_obj.inner.0,
                        event_data.recipient.0,
                        lower_tick as i64,
                        upper_tick as i64,
                    )
                    .await
                    .context("Could not insert position entity in the database")?;
            }
        }
    }

    Ok(())
}
