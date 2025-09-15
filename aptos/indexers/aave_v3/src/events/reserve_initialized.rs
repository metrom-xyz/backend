use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::SerdeAddress;
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct ReserveInitializedEventData {
    asset: SerdeAddress,
    a_token: SerdeAddress,
    variable_debt_token: SerdeAddress,
}

pub async fn handle_reserve_initialized<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing reserve initialized event");

    let pool_address = get_event_address(context.event)?;

    let event_data: ReserveInitializedEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for reserves initialized event")?;

    context
        .db
        .insert_reserve(
            context.chain_id,
            context.transaction,
            context.chain_adapter_client.clone(),
            pool_address,
            event_data.asset.0,
            event_data.a_token.0,
            event_data.variable_debt_token.0,
        )
        .in_current_span()
        .await
        .context("Could not insert reserve entity in the database")?;

    tracing::info!("Reserve initialized successfully processed");

    Ok(())
}
