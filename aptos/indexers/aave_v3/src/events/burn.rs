use alloy::primitives::I256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;
use tracing::Instrument;

use crate::{events::EventHandlerContext, utils::scale_amount};

#[derive(Deserialize)]
struct BurnData {
    pub value: SerdeU256,
    pub balance_increase: SerdeU256,
    pub index: SerdeU256,
    pub token: SerdeAddress,
    pub from: SerdeAddress,
}

pub async fn handle_burn<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing burn event");

    let pool_address = get_event_address(context.event)?;

    let event_data: BurnData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for burn event")?;

    let scaled_delta: I256 = -scale_amount(
        event_data.value.0 + event_data.balance_increase.0,
        event_data.index.0,
    )
    .try_into()
    .context("Could not convert unscaled value to I256")?;

    context
        .db
        .upsert_position(
            context.chain_id,
            context.transaction,
            context.event_index,
            pool_address,
            event_data.token.0,
            event_data.from.0,
            scaled_delta,
        )
        .in_current_span()
        .await
        .context("Could not upsert position in the database")?;

    tracing::info!("Burn successfully processed");

    Ok(())
}
