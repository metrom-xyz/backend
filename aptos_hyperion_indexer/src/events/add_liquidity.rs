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
    amount_a: SerdeU256,
    amount_b: SerdeU256,
    is_delete: bool,
}

pub async fn handle_add_liquidity<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing add liquidity event");

    let event_data: AddLiquidityData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for add liquidity event")?;

    let mut pool = context
        .db
        .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
        .await?;
    pool.token_a.tvl = pool
        .token_a
        .tvl
        .checked_add(event_data.amount_a.0)
        .with_context(|| {
            format!(
                "Could not increase token 0 TVL on pool {}: overflow",
                pool.id
            )
        })?;
    pool.token_b.tvl = pool
        .token_b
        .tvl
        .checked_add(event_data.amount_b.0)
        .with_context(|| {
            format!(
                "Could not increase token 1 TVL on pool {}: overflow",
                pool.id
            )
        })?;
    pool.liquidity = pool
        .liquidity
        .checked_add(event_data.added_lp_amount.0)
        .with_context(|| {
            format!(
                "Could not increase liquidity for pool {}: overflow",
                pool.id
            )
        })?;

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

    let added_lp_amount_i256: I256 =
        event_data.added_lp_amount.0.try_into().with_context(|| {
            format!(
                "Could not convert added LP amount {} to I256",
                event_data.added_lp_amount.0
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
        .checked_add(event_data.added_lp_amount.0)
        .with_context(|| format!("Could not increase lower tick's liquidity gross: overflow"))?;
    lower_tick.liquidity_net = lower_tick
        .liquidity_net
        .checked_add(added_lp_amount_i256)
        .with_context(|| format!("Could not increase lower tick's liquidity net: overflow"))?;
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
        .checked_add(event_data.added_lp_amount.0)
        .with_context(|| format!("Could not increase upper tick's liquidity gross: overflow"))?;
    upper_tick.liquidity_net = upper_tick
        .liquidity_net
        .checked_sub(added_lp_amount_i256)
        .with_context(|| format!("Could not decrease upper tick's liquidity net: underflow"))?;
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
        .checked_add(event_data.added_lp_amount.0)
        .with_context(|| {
            format!(
                "Could not increase liquidity for position with id {}: overflow",
                position.id
            )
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
            added_lp_amount_i256,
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

    tracing::info!("Add liquidity event successfully processed");

    Ok(())
}
