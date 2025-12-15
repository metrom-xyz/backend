use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeB256, SerdeU64, SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct Pool {
    inner: SerdeB256,
}

#[derive(Deserialize)]
struct Token {
    inner: SerdeAddress,
}

#[derive(Deserialize)]
struct CreatePoolEventData {
    pool: Pool,
    token_a: Token,
    token_b: Token,
    fee_rate: SerdeU64,
    sqrt_price: SerdeU256,
    tick: EventTick,
}

pub async fn handle_create_pool<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing create pool event");

    let event_data: CreatePoolEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for create pool event")?;

    context
        .db
        .insert_pool(
            context.chain_id,
            context.transaction,
            context.chain_adapter_client.clone(),
            event_data.pool.inner.0,
            event_data.token_a.inner.0,
            event_data.token_b.inner.0,
            event_data.fee_rate.0,
            event_data.tick.bits as i32,
            event_data.sqrt_price.0,
        )
        .await
        .context("Could not insert pool entity in the database")?;

    tracing::info!("Create pool event successfully processed");

    Ok(())
}
