use alloy::primitives::I256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, utils::scale_amount};

#[derive(Deserialize)]
struct MintData {
    pub value: SerdeU256,
    pub token: SerdeAddress,
    pub on_behalf_of: SerdeAddress,
    pub index: SerdeU256,
}

pub async fn handle_mint<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing mint event");

    let pool_address = get_event_address(context.event)?;

    let event_data: MintData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for mint event")?;

    let token_info = context
        .db
        .get_aave_token_info(context.chain_id, pool_address, event_data.token.0)
        .await
        .with_context(|| {
            format!(
                "Could not get info for Aave token at address {}",
                event_data.token.0
            )
        })?;

    let scaled_value: I256 = scale_amount(event_data.value.0, event_data.index.0)
        .try_into()
        .context("Could not convert value to I256")?;

    context
        .db
        .ensure_position_created(&token_info, event_data.on_behalf_of.0)
        .await
        .with_context(|| {
            format!(
                "Could not ensure position for owner with address {} was created",
                event_data.on_behalf_of.0
            )
        })?;

    context
        .db
        .apply_position_delta(
            &token_info,
            context.transaction.block_number,
            event_data.on_behalf_of.0,
            scaled_value,
        )
        .await
        .with_context(|| {
            format!(
                "Could not apply mint delta on position for owner {}",
                event_data.on_behalf_of.0
            )
        })?;

    context
        .db
        .create_liquidity_change_event(
            &token_info,
            &context.transaction,
            context.event_index,
            event_data.on_behalf_of.0,
            scaled_value,
        )
        .await
        .with_context(|| {
            format!(
                "Could not create liquidity change event on position for owner {}",
                event_data.on_behalf_of.0
            )
        })?;

    let (liquidity_index, supply_delta) = if !token_info.debt {
        (Some(event_data.index.0), scaled_value)
    } else {
        (None, I256::ZERO)
    };
    let (borrow_index, debt_delta) = if token_info.debt {
        (Some(event_data.index.0), scaled_value)
    } else {
        (None, I256::ZERO)
    };

    context
        .db
        .update_reserve(
            context.chain_id,
            context.transaction,
            pool_address,
            token_info.underlying,
            liquidity_index,
            borrow_index,
            supply_delta,
            debt_delta,
        )
        .await
        .context("Could not update reserves data")?;

    tracing::info!("Mint successfully processed");

    Ok(())
}
