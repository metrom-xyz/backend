use alloy::primitives::B256;
use anyhow::Context;
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct DistributeRewardEventData {
    campaign_id: B256,
    root: B256,
}

pub async fn handle_distribute_reward<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing distribute reward event");

    let event_data: DistributeRewardEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for distribute reward campaign event")?;

    let metrom_address = context.metrom_address()?;

    context
        .db
        .insert_distribute_reward_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            metrom_address,
            event_data.campaign_id,
            event_data.root,
        )
        .in_current_span()
        .await
        .context("Could not insert distribute reward event entity in the database")?;

    tracing::info!("Distribute reward event successfully processed");

    Ok(())
}
