use anyhow::Context;
use metrom_commons::types::serde::SerdeAddress;
use serde::Deserialize;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct VaultCreatedEventData {
    vault_id: SerdeAddress,
    pool_id: SerdeAddress,
    position_id: SerdeAddress,
}

pub async fn handle_vault_created<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    let event_data: VaultCreatedEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for vault created event")?;

    context
        .db
        .create_vault(
            context.cache,
            context.chain_id,
            context.transaction,
            event_data.vault_id.0,
            event_data.pool_id.0,
            event_data.position_id.0,
        )
        .await
        .context("Could not insert vault entity in the database")?;

    Ok(())
}
