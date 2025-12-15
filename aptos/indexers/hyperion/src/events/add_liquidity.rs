use alloy::primitives::I256;
use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct AddLiquidityData {
    pool_id: SerdeAddress,
    object_id: SerdeAddress,
    added_lp_amount: SerdeU256,
    pool_reserve_a: SerdeU256,
    pool_reserve_b: SerdeU256,
    active_liquidity: SerdeU256,
}

pub async fn handle_add_liquidity<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing add liquidity event");

    let event_data: AddLiquidityData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for add liquidity event")?;

    let mut pool = context
        .db
        .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
        .await?;
    pool.token_a.tvl = event_data.pool_reserve_a.0;
    pool.token_b.tvl = event_data.pool_reserve_b.0;
    pool.liquidity = event_data.active_liquidity.0;

    context
        .db
        .update_pool(context.chain_id, context.transaction, pool)
        .await
        .with_context(|| {
            format!(
                "Could not update pool with id {} in chain with id {}",
                event_data.pool_id.0, context.chain_id
            )
        })?;

    let mut position = context
        .db
        .get_position_or_throw(context.chain_id, event_data.object_id.0)
        .await?;

    let mut lower_tick = context
        .db
        .get_or_create_tick(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            position.lower_tick,
        )
        .await?;
    lower_tick.liquidity_gross += event_data.added_lp_amount.0;
    lower_tick.liquidity_net += event_data.added_lp_amount.0;
    context
        .db
        .update_tick(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            lower_tick,
        )
        .await?;

    let mut upper_tick = context
        .db
        .get_or_create_tick(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            position.upper_tick,
        )
        .await?;
    upper_tick.liquidity_gross += event_data.added_lp_amount.0;
    upper_tick.liquidity_net -= event_data.added_lp_amount.0;
    context
        .db
        .update_tick(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            upper_tick,
        )
        .await?;

    if !event_data.added_lp_amount.0.is_zero() {
        position.liquidity += event_data.added_lp_amount.0;

        context
            .db
            .update_position(
                context.chain_id,
                context.transaction,
                event_data.pool_id.0,
                position,
            )
            .await?;

        let delta: I256 = event_data.added_lp_amount.0.try_into()?;
        context
            .db
            .create_liquidity_change_event(
                context.chain_id,
                context.transaction,
                context.event_index,
                event_data.pool_id.0,
                event_data.object_id.0,
                delta,
            )
            .await?;
    }

    tracing::info!("Add liquidity event successfully processed");

    Ok(())
}
