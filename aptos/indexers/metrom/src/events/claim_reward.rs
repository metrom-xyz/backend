use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeAddress, SerdeB256, SerdeU64};
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct ClaimRewardEventData {
    campaign_id: SerdeB256,
    token: SerdeAddress,
    amount: SerdeU64,
    receiver: SerdeAddress,
}

pub async fn handle_claim_reward<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing claim reward event");

    let event_data: ClaimRewardEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for claim reward campaign event")?;

    let metrom_address = get_event_address(context.event)?;

    context
        .db
        .insert_claim_event(
            context.chain_adapter_client,
            context.chain_id,
            context.transaction,
            context.event_index,
            metrom_address,
            event_data.campaign_id.0,
            event_data.token.0,
            event_data.amount.0,
            event_data.receiver.0,
        )
        .in_current_span()
        .await
        .context("Could not insert claim event entity in the database")?;

    tracing::info!("Claim reward event successfully processed");

    Ok(())
}
