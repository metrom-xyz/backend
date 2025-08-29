use alloy::primitives::I256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct ReserveDataUpdatedEventData {
    reserve: SerdeAddress,
    liquidity_index: SerdeU256,
    variable_borrow_index: SerdeU256,
}

pub async fn handle_reserve_data_updated<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing reserve data updated event");

    let pool_address = get_event_address(context.event)?;

    let event_data: ReserveDataUpdatedEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for reserve data updated event")?;

    context
        .db
        .update_reserve(
            context.chain_id,
            context.transaction,
            context.event_index,
            pool_address,
            event_data.reserve.0,
            Some(event_data.liquidity_index.0),
            Some(event_data.variable_borrow_index.0),
            I256::ZERO,
            I256::ZERO,
        )
        .in_current_span()
        .await
        .context("Could not update reserve entity in the database")?;

    tracing::info!("Reserve initialized successfully processed");

    Ok(())
}
