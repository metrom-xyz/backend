use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct SwapData {
    pool_id: SerdeAddress,
    pool_reserve_a: SerdeU256,
    pool_reserve_b: SerdeU256,
    current_tick: EventTick,
    sqrt_price: SerdeU256,
    active_liquidity: SerdeU256,
}

pub async fn handle_swap<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing swap event");

    let event_data: SwapData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for swap event")?;

    let mut pool = context
        .db
        .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
        .await?;

    pool.update_token_a_tvl(event_data.pool_reserve_a.0);
    pool.update_token_b_tvl(event_data.pool_reserve_b.0);
    pool.update_liquidity(event_data.active_liquidity.0);
    pool.update_tick(event_data.current_tick.bits as i32);
    pool.update_sqrt_price_x64(event_data.sqrt_price.0);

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

    tracing::info!("Swap event successfully processed");

    Ok(())
}
