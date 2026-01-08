use alloy::primitives::I256;
use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct AddLiquidityV3Data {
    pool_reserve_a: SerdeU256,
    pool_reserve_b: SerdeU256,
    current_tick: EventTick,
    sqrt_price: SerdeU256,
    active_liquidity: SerdeU256,
}

#[derive(Deserialize)]
struct AddLiquidityData {
    pool_id: SerdeAddress,
    object_id: SerdeAddress,
    added_lp_amount: SerdeU256,
    is_delete: bool,
    #[serde(flatten)]
    v3_data: Option<AddLiquidityV3Data>,
}

pub async fn handle_add_liquidity<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing add liquidity event");

    let event_data: AddLiquidityData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for add liquidity event")?;

    let pool_id = event_data.pool_id.0;

    if let Some(v3_data) = event_data.v3_data {
        let mut pool = context
            .db
            .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
            .await?;

        pool.token_a.tvl = v3_data.pool_reserve_a.0;
        pool.token_b.tvl = v3_data.pool_reserve_b.0;
        pool.liquidity = v3_data.active_liquidity.0;
        pool.tick = v3_data.current_tick.bits as i32;
        pool.sqrt_price_x64 = v3_data.sqrt_price.0;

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
    }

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
        .with_context(|| format!("Could not increase lower tick's liquidity gross on pool with id {pool_id}: overflow"))?;
    lower_tick.liquidity_net = lower_tick
        .liquidity_net
        .checked_add(added_lp_amount_i256)
        .with_context(|| {
            format!(
                "Could not increase lower tick's liquidity net on pool with id {pool_id}: overflow"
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
        .checked_add(event_data.added_lp_amount.0)
        .with_context(|| format!("Could not increase upper tick's liquidity gross on pool with id {pool_id}: overflow"))?;
    upper_tick.liquidity_net = upper_tick
        .liquidity_net
        .checked_sub(added_lp_amount_i256)
        .with_context(|| {
            format!(
                "Could not decrease upper tick's liquidity net on pool with id {pool_id}: underflow"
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
        .checked_add(event_data.added_lp_amount.0)
        .with_context(|| {
            format!(
                "Could not increase liquidity for position with id {} on pool with id {}: overflow",
                position.id, pool_id
            )
        })?;
    position.deleted = event_data.is_delete;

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
