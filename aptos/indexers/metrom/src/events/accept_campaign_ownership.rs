use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeB256};
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct AcceptCampaignOwnershipEventData {
    campaign_id: SerdeB256,
    owner: SerdeAddress,
}

pub async fn handle_accept_campaign_ownership<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing accept campaign ownership event");

    let event_data: AcceptCampaignOwnershipEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for accept campaign ownership event")?;

    context
        .db
        .update_campaign_owner(
            context.chain_id,
            event_data.campaign_id.0,
            event_data.owner.0,
        )
        .in_current_span()
        .await
        .context("Could not upsert whitelisted token entity in the database")?;

    tracing::info!("Accept campaign ownership event successfully processed");

    Ok(())
}
