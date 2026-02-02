use anyhow::Context;
use metrom_commons::types::serde::{SerdeAddress, SerdeU256};
use serde::Deserialize;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct RewardsToLiquidityEventData {
    sender: SerdeAddress,
    vault_id: SerdeAddress,
    liquidity_token_amount: SerdeU256,
}

pub async fn handle_rewards_to_liquidity<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    let event_data: RewardsToLiquidityEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for rewards to liquidity event")?;

    let position = context
        .db
        .get_or_create_position(
            context.cache,
            context.chain_id,
            context.transaction,
            event_data.vault_id.0,
            event_data.sender.0,
        )
        .await?;
    position
        .increase_shares(event_data.liquidity_token_amount.0)
        .with_context(|| {
            format!(
                "Could not increase shares for position with owner {} on vault with id {}",
                position.owner(),
                event_data.vault_id.0
            )
        })?;

    Ok(())
}
