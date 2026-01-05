use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct SwapAfterData {
    pool_id: SerdeAddress,
    liquidity: SerdeU256,
    sqrt_price: SerdeU256,
    tick: EventTick,
}

pub async fn handle_swap_after<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing swap after event");

    let event_data: SwapAfterData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for swap after event")?;

    let tick = event_data.tick.bits as i32;
    let sqrt_price_x64 = event_data.sqrt_price.0;

    let mut pool = context
        .db
        .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
        .await?;

    pool.liquidity = event_data.liquidity.0;
    pool.sqrt_price_x64 = sqrt_price_x64;
    pool.tick = tick;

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

    context
        .db
        .create_swap_change_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            event_data.pool_id.0,
            tick,
            sqrt_price_x64,
        )
        .await?;

    tracing::info!("Swap after event successfully processed");

    Ok(())
}
