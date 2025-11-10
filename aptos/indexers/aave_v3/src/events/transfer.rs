use alloy::primitives::I256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, utils::scale_amount};

#[derive(Deserialize)]
struct TransferData {
    pub value: SerdeU256, // this value already includes the interests accrued since last time
    pub token: SerdeAddress,
    pub from: SerdeAddress,
    pub to: SerdeAddress,
}

pub async fn handle_transfer<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing transfer event");

    let pool_address = get_event_address(context.event)?;

    let event_data: TransferData = serde_json::from_str(&context.event.data)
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

    let (current_liquidity_index, current_borrow_index) = context
        .db
        .get_current_indexes(context.chain_id, pool_address, event_data.token.0)
        .await
        .context("Could not get current indexes")?;

    let scaled_value: I256 = scale_amount(
        event_data.value.0,
        if token_info.debt {
            current_borrow_index
        } else {
            current_liquidity_index
        },
    )
    .try_into()
    .context("Could not convert value to I256")?;

    if event_data.from.0.is_zero() {
        // mint
        if scaled_value.is_negative() {
            anyhow::bail!(
                "Detected mint with negative delta for user {} at transaction with version {}",
                event_data.to.0,
                context.transaction.version
            );
        }

        context
            .db
            .ensure_position_created(&token_info, event_data.to.0)
            .await
            .with_context(|| {
                format!(
                    "Could not ensure position for owner with address {} was created",
                    event_data.to.0
                )
            })?;

        context
            .db
            .apply_position_delta(
                &token_info,
                context.transaction.block_number,
                event_data.to.0,
                scaled_value,
            )
            .await
            .with_context(|| {
                format!(
                    "Could not apply mint delta on position for owner {}",
                    event_data.to.0
                )
            })?;

        context
            .db
            .create_liquidity_change_event(
                &token_info,
                &context.transaction,
                context.event_index,
                event_data.to.0,
                scaled_value,
            )
            .await
            .with_context(|| {
                format!(
                    "Could not create liquidity change event on position for owner {}",
                    event_data.to.0
                )
            })?;
    } else if event_data.to.0.is_zero() {
        // burn
        context
            .db
            .apply_position_delta(
                &token_info,
                context.transaction.block_number,
                event_data.from.0,
                -scaled_value,
            )
            .await
            .with_context(|| {
                format!(
                    "Could not apply burn delta on position for owner {}",
                    event_data.from.0
                )
            })?;

        context
            .db
            .create_liquidity_change_event(
                &token_info,
                &context.transaction,
                context.event_index,
                event_data.from.0,
                -scaled_value,
            )
            .await
            .with_context(|| {
                format!(
                    "Could not create liquidity change event on position for owner {}",
                    event_data.from.0
                )
            })?;
    } else {
        // transfer

        if scaled_value.is_negative() {
            anyhow::bail!(
                "Detected transfer with negative delta for users {} and {} at transaction with version {}",
                event_data.from.0,
                event_data.to.0,
                context.transaction.version
            );
        }

        context
            .db
            .ensure_position_created(&token_info, event_data.to.0)
            .await
            .with_context(|| {
                format!(
                    "Could not ensure position for owner with address {} was created",
                    event_data.to.0
                )
            })?;

        context
            .db
            .apply_position_delta(
                &token_info,
                context.transaction.block_number,
                event_data.from.0,
                -scaled_value,
            )
            .await
            .with_context(|| {
                format!(
                    "Could not apply transfer delta on position for owner {}",
                    event_data.from.0
                )
            })?;
        context
            .db
            .apply_position_delta(
                &token_info,
                context.transaction.block_number,
                event_data.to.0,
                scaled_value,
            )
            .await
            .with_context(|| {
                format!(
                    "Could not apply mint delta on position for owner {}",
                    event_data.to.0
                )
            })?;

        context
            .db
            .create_liquidity_transfer_event(
                &token_info,
                &context.transaction,
                context.event_index,
                event_data.from.0,
                event_data.to.0,
                scaled_value.try_into().unwrap(),
            )
            .await
            .with_context(|| {
                format!(
                    "Could not create liquidity transfer event for owners {} and {}",
                    event_data.from.0, event_data.to.0
                )
            })?;
    }

    let supply_delta = if !token_info.debt {
        scaled_value
    } else {
        I256::ZERO
    };
    let debt_delta = if token_info.debt {
        scaled_value
    } else {
        I256::ZERO
    };

    context
        .db
        .update_reserve(
            context.chain_id,
            context.transaction,
            pool_address,
            token_info.underlying,
            None,
            None,
            supply_delta,
            debt_delta,
        )
        .await
        .context("Could not update reserves data")?;

    tracing::info!("Transfer successfully processed");

    Ok(())
}
