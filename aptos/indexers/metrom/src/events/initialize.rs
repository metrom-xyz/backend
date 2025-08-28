use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use tracing::Instrument;

use crate::events::EventHandlerContext;

pub async fn handle_initialize<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing initialize event");

    let metrom_address = get_event_address(context.event)?;

    context
        .db
        .insert_metrom(context.chain_id, context.transaction, metrom_address)
        .in_current_span()
        .await
        .context("Could not insert transaction entity in the database")?;

    tracing::info!("Initialize event successfully processed");

    Ok(())
}
