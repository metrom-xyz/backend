use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    Object, aptos_indexer_processor_sdk::aptos_protos::transaction::v1::write_set_change::Change,
};
use metrom_commons::types::{address::Address, serde::SerdeU256};
use serde::Deserialize;

use crate::{events::EventHandlerContext, types::EventTick};

#[derive(Deserialize)]
struct PoolData {
    sqrt_price: SerdeU256,
    tick: EventTick,
}

#[derive(Deserialize)]
struct SwapEventData {
    pool_obj: Object,
    pool_balance_0: SerdeU256,
    pool_balance_1: SerdeU256,
}

pub async fn handle_swap<'a>(
    context: EventHandlerContext<'a>,
    pool_resource_id: &String,
) -> anyhow::Result<()> {
    let event_data: SwapEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for swap event")?;

    for (i, change) in context.transaction.changes.iter().enumerate() {
        if let Some(ref change) = change.change
            && let Change::WriteResource(write) = change
            && &write.type_str == pool_resource_id
        {
            let object_id: Address = write.address.parse().with_context(|| {
                format!(
                    "Could not deserialize state change object id in transaction with version {} at index {}",
                    context.transaction.version, i
                )
            })?;

            if object_id == event_data.pool_obj.inner.0 {
                let data: PoolData = serde_json::from_str(&write.data).with_context(|| format!(
                    "Could not deserialize pool change set data in transaction with version {} at index {}",
                    context.transaction.version,
                    i
                ))?;

                let tick: u64 = data.tick.bits.0.try_into().unwrap();

                let pool = context.db
                    .get_pool_or_throw(context.cache, context.chain_id, object_id)
                    .await
                    .with_context(|| format!(
                        "Could not get pool with id {} in chain with id {} while processing a state change", object_id, context.chain_id)
                    )?;
                pool.update_token_0_tvl(event_data.pool_balance_0.0);
                pool.update_token_1_tvl(event_data.pool_balance_1.0);
                pool.update_sqrt_price_x64(data.sqrt_price.0);
                pool.update_tick(tick as i64);
            }
        }
    }

    Ok(())
}
