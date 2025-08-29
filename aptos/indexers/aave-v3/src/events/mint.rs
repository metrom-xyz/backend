use alloy::primitives::I256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;
use tracing::Instrument;

use crate::{events::EventHandlerContext, utils::normalize_amount};

#[derive(Deserialize)]
struct MintData {
    pub value: SerdeU256, // this already includes the balance increase from interests
    pub index: SerdeU256,
    pub token: SerdeAddress,
    pub on_behalf_of: SerdeAddress,
}

pub async fn handle_mint<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing mint event");

    let pool_address = get_event_address(context.event)?;

    let event_data: MintData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for mint event")?;

    let normalized_value: I256 = normalize_amount(event_data.value.0, event_data.index.0)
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
            event_data.on_behalf_of.0,
            normalized_value,
        )
        .in_current_span()
        .await
        .context("Could not upsert position in the database")?;

    tracing::info!("Mint successfully processed");

    Ok(())
}
