use alloy::primitives::{B256, U64};
use anyhow::Context;
use metrom_commons::types::address::Address;
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct ClaimRewardEventData {
    campaign_id: B256,
    token: Address,
    amount: U64,
    receiver: Address,
}

pub async fn handle_claim_reward<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing claim reward event");

    let event_data: ClaimRewardEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for claim reward campaign event")?;

    let metrom_address = context.metrom_address()?;

    context
        .db
        .insert_claim_event(
            context.chain_adapter_client,
            context.chain_id,
            context.transaction,
            context.event_index,
            metrom_address,
            event_data.campaign_id,
            event_data.token,
            event_data.amount,
            event_data.receiver,
        )
        .in_current_span()
        .await
        .context("Could not insert claim event entity in the database")?;

    tracing::info!("Claim reward event successfully processed");

    Ok(())
}
