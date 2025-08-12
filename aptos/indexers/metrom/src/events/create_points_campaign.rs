use alloy::primitives::{B256, U64};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use serde::Deserialize;

use crate::{db::campaigns::PointsCampaign, events::EventHandlerContext};

#[derive(Deserialize)]
struct CreatePointsCampaignEventData<'a> {
    id: B256,
    owner: Address,
    from: NaiveDateTime,
    to: NaiveDateTime,
    kind: u32,
    data: &'a [u8],
    specification_hash: Option<B256>,
    points: U64,
}

pub async fn handle_create_points_campaign<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    let event_data: CreatePointsCampaignEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for create points campaign event")?;

    let metrom_address = context.metrom_address()?;

    let campaign = PointsCampaign {
        id: event_data.id,
        creation_timestamp: DateTime::from_timestamp(
            context
                .transaction
                .timestamp
                .context("No timestamp in transaction")?
                .seconds,
            0,
        )
        .context("Could not build transaction timestamp")?
        .naive_utc(),
        creation_block_number: context.transaction.block_height,
        owner: event_data.owner,
        from: event_data.from,
        to: event_data.to,
        kind: event_data.kind as i32,
        data: event_data.data,
        specification_hash: event_data.specification_hash,
        points: event_data.points,
    };

    context
        .db
        .insert_points_campaign(
            metrom_address,
            context.transaction.version,
            context.event_index,
            campaign,
        )
        .await
        .context("Could not insert points campaign entity in the database")?;

    tracing::info!("Create points campaign event successfully processed");

    Ok(())
}
