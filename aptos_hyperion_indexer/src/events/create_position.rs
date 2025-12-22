use anyhow::Context;
use metrom_commons::types::serde::SerdeAddress;
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct CreatePositionEventData {
    pool_id: SerdeAddress,
    object_id: SerdeAddress,
    tick_lower: EventTick,
    tick_upper: EventTick,
}

pub async fn handle_create_position<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing create position event");

    let event_data: CreatePositionEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for create position event")?;

    context
        .db
        .get_or_create_position(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            event_data.object_id.0,
            event_data.tick_lower.bits as i32,
            event_data.tick_upper.bits as i32,
        )
        .await
        .context("Could not insert position entity in the database")?;

    tracing::info!("Create position event successfully processed");

    Ok(())
}
