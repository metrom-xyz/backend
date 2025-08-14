use anyhow::Context;

use crate::events::EventHandlerContext;

pub async fn handle_initialize<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    let metrom_address = context.metrom_address()?;

    context
        .db
        .insert_metrom(context.transaction, metrom_address)
        .await
        .context("Could not insert transaction entity in the database")?;

    tracing::info!("Initialize event successfully processed");

    Ok(())
}
