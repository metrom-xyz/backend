use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::SerdeB256;
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct DistributeRewardEventData {
    campaign_id: SerdeB256,
    root: SerdeB256,
    data_hash: SerdeB256,
}

pub async fn handle_distribute_reward<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing distribute reward event");

    let event_data: DistributeRewardEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for distribute reward campaign event")?;

    let metrom_address = get_event_address(context.event)?;

    context
        .db
        .insert_distribute_reward_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            metrom_address,
            event_data.campaign_id.0,
            event_data.root.0,
            event_data.data_hash.0,
        )
        .in_current_span()
        .await
        .context("Could not insert distribute reward event entity in the database")?;

    tracing::info!("Distribute reward event successfully processed");

    Ok(())
}
