use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeI256};
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct MintData {
    pub value: SerdeI256, // this already inclused the balance increase from interests
    pub token: SerdeAddress,
    pub on_behalf_of: SerdeAddress,
}

pub async fn handle_mint<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing mint event");

    let event_data: MintData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for mint event")?;

    context
        .db
        .upsert_position(
            context.chain_id,
            context.transaction,
            context.event_index,
            event_data.token.0,
            event_data.on_behalf_of.0,
            event_data.value.0,
        )
        .in_current_span()
        .await
        .context("Could not upsert position in the database")?;

    tracing::info!("Mint successfully processed");

    Ok(())
}
