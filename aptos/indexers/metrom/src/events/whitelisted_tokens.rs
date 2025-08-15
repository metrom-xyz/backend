use alloy::primitives::U64;
use anyhow::Context;
use metrom_commons::types::address::Address;
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct SetMinimumTokenRateEventData {
    token: Address,
    minimum_rate: U64,
}

pub async fn handle_set_minimum_token_rate<'a>(
    context: EventHandlerContext<'a>,
    reward: bool,
) -> anyhow::Result<()> {
    tracing::info!("Processing set minimum token rate event");

    let event_data: SetMinimumTokenRateEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for set minimum token rate event")?;

    let metrom_address = context.metrom_address()?;

    context
        .db
        .upsert_whitelisted_token(
            context.chain_adapter_client,
            context.chain_id,
            metrom_address,
            event_data.token,
            event_data.minimum_rate,
            reward,
        )
        .in_current_span()
        .await
        .context("Could not upsert whitelisted token entity in the database")?;

    tracing::info!("Set minimum whitelisted token rate event successfully processed");

    Ok(())
}
