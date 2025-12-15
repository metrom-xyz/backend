use alloy::primitives::I256;
use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct RemoveLiquidityData {
    pool_id: SerdeAddress,
    object_id: SerdeAddress,
    burned_lp_amount: SerdeU256,
    pool_reserve_a: SerdeU256,
    pool_reserve_b: SerdeU256,
    current_tick: EventTick,
    sqrt_price: SerdeU256,
    active_liquidity: SerdeU256,
}

pub async fn handle_remove_liquidity<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing remove liquidity event");

    let event_data: RemoveLiquidityData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for remove liquidity event")?;

    let mut pool = context
        .db
        .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
        .await?;

    pool.token_a.tvl = event_data.pool_reserve_a.0;
    pool.token_b.tvl = event_data.pool_reserve_b.0;
    pool.tick = event_data.current_tick.bits as i32;
    pool.sqrt_price_x96 = event_data.sqrt_price.0;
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
    lower_tick.liquidity_gross -= event_data.burned_lp_amount.0;
    lower_tick.liquidity_net -= event_data.burned_lp_amount.0;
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
    upper_tick.liquidity_gross -= event_data.burned_lp_amount.0;
    upper_tick.liquidity_net += event_data.burned_lp_amount.0;
    context
        .db
        .update_tick(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            upper_tick,
        )
        .await?;

    if !event_data.burned_lp_amount.0.is_zero() {
        position.liquidity -= event_data.burned_lp_amount.0;

        context
            .db
            .update_position(
                context.chain_id,
                context.transaction,
                event_data.pool_id.0,
                position,
            )
            .await?;

        let burned: I256 = event_data.burned_lp_amount.0.try_into()?;
        context
            .db
            .create_liquidity_change_event(
                context.chain_id,
                context.transaction,
                context.event_index,
                event_data.pool_id.0,
                event_data.object_id.0,
                -burned,
            )
            .await?;
    }

    tracing::info!("Remove liquidity event successfully processed");

    Ok(())
}
