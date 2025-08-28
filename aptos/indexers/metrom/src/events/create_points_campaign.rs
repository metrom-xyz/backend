use anyhow::Context;
use metrom_aptos_indexer_sdk::{types::Optional32Bytes, utils::get_event_address};
use metrom_commons::{
    types::serde::{SerdeAddress, SerdeB256, SerdeBytes, SerdeU64, SerdeU256},
    utils::u256_to_naive_date_time,
};
use serde::Deserialize;
use tracing::Instrument;

use crate::{db::campaigns::PointsCampaign, events::EventHandlerContext};

#[derive(Deserialize)]
struct CreatePointsCampaignEventData {
    id: SerdeB256,
    owner: SerdeAddress,
    from: SerdeU256,
    to: SerdeU256,
    kind: u32,
    data: SerdeBytes,
    specification_hash: Optional32Bytes,
    points: SerdeU64,
}

pub async fn handle_create_points_campaign<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing create points campaign event");

    let mut event_data: CreatePointsCampaignEventData =
        serde_json::from_str(&context.event.data)
            .context("Could not deserialize data for create points campaign event")?;

    let metrom_address = get_event_address(context.event)?;

    let campaign = PointsCampaign {
        id: event_data.id.0,
        creation_timestamp: context.transaction.timestamp,
        creation_block_number: context.transaction.block_number,
        owner: event_data.owner.0,
        from: u256_to_naive_date_time(event_data.from.0)?,
        to: u256_to_naive_date_time(event_data.to.0)?,
        kind: event_data.kind as i32,
        data: event_data.data.0,
        specification_hash: event_data.specification_hash.vec.pop().map(|hash| hash.0),
        points: event_data.points.0,
    };

    context
        .db
        .insert_points_campaign(
            context.chain_id,
            metrom_address,
            context.transaction,
            context.event_index,
            campaign,
        )
        .in_current_span()
        .await
        .context("Could not insert points campaign entity in the database")?;

    tracing::info!("Create points campaign event successfully processed");

    Ok(())
}
