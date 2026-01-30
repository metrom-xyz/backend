use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct WithdrawEventData {
    vault_id: SerdeAddress,
    sender: SerdeAddress,
    removed_shares: SerdeU256,
}

pub async fn handle_withdraw<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    let event_data: WithdrawEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize deposit data for deposit event")?;

    let position = context
        .db
        .get_position(
            context.cache,
            context.chain_id,
            event_data.vault_id.0,
            event_data.sender.0,
        )
        .await?;

    if let Some(position) = position {
        position
            .decrease_shares(event_data.removed_shares.0)
            .with_context(|| {
                format!(
                    "Could not decrease shares for position with owner {} on vault with id {}",
                    position.owner(),
                    event_data.vault_id.0
                )
            })?;
    }

    Ok(())
}
