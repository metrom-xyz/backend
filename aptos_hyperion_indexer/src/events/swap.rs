use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::WrappedAddress};

#[derive(Deserialize)]
struct SwapData {
    pool_id: SerdeAddress,
    amount_in: SerdeU256,
    amount_out: SerdeU256,
    from_token: WrappedAddress,
}

pub async fn handle_swap<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing swap event");

    let event_data: SwapData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for swap event")?;

    let mut pool = context
        .db
        .get_pool_or_throw(context.chain_id, event_data.pool_id.0)
        .await?;
    let pool_id = pool.id;

    if event_data.from_token.inner.0 == pool.token_a.address {
        pool.token_a.tvl = pool
            .token_a
            .tvl
            .checked_add(event_data.amount_in.0)
            .with_context(|| {
                format!("Could not increase token 0 TVL on pool {pool_id} on swap: overflow")
            })?;
        pool.token_b.tvl = pool
            .token_b
            .tvl
            .checked_sub(event_data.amount_out.0)
            .with_context(|| {
                format!("Could not decrease token 1 TVL on pool {pool_id} on swap: underflow")
            })?;
    } else {
        pool.token_a.tvl = pool
            .token_a
            .tvl
            .checked_sub(event_data.amount_out.0)
            .with_context(|| {
                format!("Could not decrease token 0 TVL on pool {pool_id} on swap: underflow")
            })?;
        pool.token_b.tvl = pool
            .token_b
            .tvl
            .checked_add(event_data.amount_in.0)
            .with_context(|| {
                format!("Could not increase token 1 TVL on pool {pool_id} on swap: overflow")
            })?;
    }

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
