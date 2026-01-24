use alloy::primitives::I256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::Object;
use metrom_commons::types::serde::SerdeU256;
use serde::Deserialize;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct IncreaseLiquidityEventData {
    pool_obj: Object,
    token_obj: Object,
    liquidity: SerdeU256,
    pool_balance_0: SerdeU256,
    pool_balance_1: SerdeU256,
}

pub async fn handle_increase_liquidity<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    let event_data: IncreaseLiquidityEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for increase liquidity event")?;

    let pool_id = event_data.pool_obj.inner.0;

    let (lower_tick, upper_tick) = {
        let position = context
            .db
            .get_position_or_throw(
                context.cache,
                context.chain_id,
                event_data.token_obj.inner.0,
            )
            .await?;
        (position.lower_tick(), position.upper_tick())
    };

    let pool = context
        .db
        .get_pool_or_throw(context.cache, context.chain_id, pool_id)
        .await?;

    pool.update_token_0_tvl(event_data.pool_balance_0.0);
    pool.update_token_1_tvl(event_data.pool_balance_1.0);
    if lower_tick <= pool.tick() && upper_tick > pool.tick() {
        pool.increase_liquidity(event_data.liquidity.0)
            .with_context(|| {
                format!("Could not increase active liquidity in pool with id {pool_id}")
            })?;
    }

    let liquidity_i256: I256 = event_data.liquidity.0.try_into().with_context(|| {
        format!(
            "Could not convert liquidity {} to I256",
            event_data.liquidity.0
        )
    })?;

    let lower_tick = context
        .db
        .get_or_create_tick(
            context.cache,
            context.chain_id,
            context.transaction,
            pool_id,
            lower_tick,
        )
        .await?;
    lower_tick
        .increase_liquidity_gross(event_data.liquidity.0)
        .with_context(|| {
            format!("Could not increase lower tick's liquidity gross on pool with id {pool_id}")
        })?;
    lower_tick
        .increase_liquidity_net(liquidity_i256)
        .with_context(|| {
            format!("Could not increase lower tick's liquidity net on pool with id {pool_id}")
        })?;

    let upper_tick = context
        .db
        .get_or_create_tick(
            context.cache,
            context.chain_id,
            context.transaction,
            pool_id,
            upper_tick,
        )
        .await?;
    upper_tick
        .increase_liquidity_gross(event_data.liquidity.0)
        .with_context(|| {
            format!("Could not increase upper tick's liquidity gross on pool with id {pool_id}")
        })?;
    upper_tick
        .decrease_liquidity_net(liquidity_i256)
        .with_context(|| {
            format!("Could not decrease upper tick's liquidity net on pool with id {pool_id}")
        })?;

    let position = context
        .db
        .get_position_or_throw(
            context.cache,
            context.chain_id,
            event_data.token_obj.inner.0,
        )
        .await?;
    position
        .increase_liquidity(event_data.liquidity.0)
        .with_context(|| {
            format!(
                "Could not increase liquidity for position with id {} on pool with id {}",
                position.id(),
                pool_id
            )
        })?;

    Ok(())
}
