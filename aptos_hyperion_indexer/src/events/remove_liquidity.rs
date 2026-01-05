use alloy::primitives::I256;
use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct RemoveLiquidityData {
    pool_id: SerdeAddress,
    object_id: SerdeAddress,
    burned_lp_amount: SerdeU256,
    amount_a: SerdeU256,
    amount_b: SerdeU256,
    is_delete: bool,
}

pub async fn handle_remove_liquidity<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing remove liquidity event");

    let event_data: RemoveLiquidityData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for remove liquidity event")?;

    let mut pool = context
        .db
        .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
        .await?;
    let pool_id = pool.id;

    pool.token_a.tvl = pool
        .token_a
        .tvl
        .checked_sub(event_data.amount_a.0)
        .with_context(|| format!("Could not decrease token 0 TVL on pool {pool_id}: underflow"))?;
    pool.token_b.tvl = pool
        .token_b
        .tvl
        .checked_sub(event_data.amount_b.0)
        .with_context(|| format!("Could not decrease token 1 TVL on pool {pool_id}: underflow"))?;
    pool.liquidity = pool
        .liquidity
        .checked_sub(event_data.burned_lp_amount.0)
        .with_context(|| format!("Could not decrease liquidity for pool {pool_id}: underflow"))?;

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

    let burned_lp_amount_i256: I256 =
        event_data.burned_lp_amount.0.try_into().with_context(|| {
            format!(
                "Could not convert burned LP amount {} to I256",
                event_data.burned_lp_amount.0
            )
        })?;

    let mut lower_tick = context
        .db
        .get_or_create_tick(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            position.lower_tick,
        )
        .await?;
    lower_tick.liquidity_gross = lower_tick
        .liquidity_gross
        .checked_sub(event_data.burned_lp_amount.0)
        .with_context(|| {
            format!(
                "Could not decrease lower tick's liquidity gross on pool with id {pool_id}: underflow",
            )
        })?;
    lower_tick.liquidity_net = lower_tick
        .liquidity_net
        .checked_sub(burned_lp_amount_i256)
        .with_context(|| {
            format!(
                "Could not decrease lower tick's liquidity net on pool with id {pool_id}: underflow",
            )
        })?;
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
    upper_tick.liquidity_gross = upper_tick
        .liquidity_gross
        .checked_sub(event_data.burned_lp_amount.0)
        .with_context(|| {
            format!(
                "Could not decrease upper tick's liquidity gross on pool with id {pool_id}: underflow",
            )
        })?;
    upper_tick.liquidity_net = upper_tick
        .liquidity_net
        .checked_add(burned_lp_amount_i256)
        .with_context(|| {
            format!(
                "Could not increase upper tick's liquidity net on pool with id {pool_id}: overflow",
            )
        })?;
    context
        .db
        .update_tick(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            upper_tick,
        )
        .await?;

    position.liquidity = position
        .liquidity
        .checked_sub(event_data.burned_lp_amount.0)
        .with_context(|| {
            format!("Could not subtract removed liquidity from position: underflow")
        })?;
    position.deleted = event_data.is_delete;

    context
        .db
        .create_liquidity_change_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            event_data.pool_id.0,
            position.id,
            -burned_lp_amount_i256,
        )
        .await?;

    context
        .db
        .update_position(
            context.chain_id,
            context.transaction,
            event_data.pool_id.0,
            position,
        )
        .await?;

    tracing::info!("Remove liquidity event successfully processed");

    Ok(())
}
