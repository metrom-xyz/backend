use anyhow::Context;

use crate::processor::ProcessorContext;

pub async fn handle_accept_campaign_ownership<'a>(
    context: ProcessorContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing accept campaign ownership event");

    context
        .db
        .update_campaign_owner(
            context.chain_id,
            context.instruction.accounts[1].pubkey.to_bytes(),
            context.instruction.accounts[0].pubkey.to_bytes(),
        )
        .await
        .context("Could not upsert whitelisted token entity in the database")?;

    tracing::info!("Accept campaign ownership event successfully processed");

    Ok(())
}
