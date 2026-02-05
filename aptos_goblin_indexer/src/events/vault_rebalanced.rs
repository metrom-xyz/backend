use anyhow::Context;
use metrom_commons::types::serde::SerdeAddress;
use serde::Deserialize;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct VaultCreatedEventData {
    vault_id: SerdeAddress,
    pool_id: SerdeAddress,
    new_position_id: SerdeAddress,
}

pub async fn handle_vault_rebalanced<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    let event_data: VaultCreatedEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for vault created event")?;

    let vault = context
        .db
        .get_vault_or_throw(
            context.cache,
            context.chain_id,
            event_data.vault_id.0,
            event_data.pool_id.0,
        )
        .await?;

    vault.set_position_id(event_data.new_position_id.0);

    Ok(())
}
