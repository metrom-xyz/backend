use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;
use tracing::Instrument;

use crate::{events::EventHandlerContext, utils::scale_amount};

#[derive(Deserialize)]
struct MintData {
    pub value: SerdeU256, // this value already includes the interests accrued since last time
    pub balance_increase: SerdeU256,
    pub index: SerdeU256,
    pub token: SerdeAddress,
    pub on_behalf_of: SerdeAddress,
}

pub async fn handle_mint<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing mint event");

    let pool_address = get_event_address(context.event)?;

    let event_data: MintData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for mint event")?;

    let signed_value: I256 = event_data
        .value
        .0
        .try_into()
        .context("Could not convert value to I256")?;
    let signed_balance_increase: I256 = event_data
        .balance_increase
        .0
        .try_into()
        .context("Could not convert balance increase to I256")?;

    let scaled_delta: I256 = if signed_value - signed_balance_increase < I256::ZERO {
        // Here we are dealing with a mint generated from a burn call. This happens when the
        // balance increase due to accrued interests since the last time the position was updated
        // exceed the burnt amount

        let burnt_delta = signed_value - signed_balance_increase;
        let positive_net_burnt_value: U256 = (-burnt_delta)
            .try_into()
            .context("Could not convert signed value back to unsigned")?;

        -scale_amount(positive_net_burnt_value, event_data.index.0)
            .try_into()
            .context("Could not convert scaled delta to I256")?
    } else {
        scale_amount(
            event_data.value.0 - event_data.balance_increase.0,
            event_data.index.0,
        )
        .try_into()
        .context("Could not convert scaled delta to I256")?
    };

    context
        .db
        .upsert_position(
            context.chain_id,
            context.transaction,
            context.event_index,
            pool_address,
            event_data.token.0,
            event_data.on_behalf_of.0,
            scaled_delta,
        )
        .in_current_span()
        .await
        .context("Could not upsert position in the database")?;

    tracing::info!("Mint successfully processed");

    Ok(())
}
