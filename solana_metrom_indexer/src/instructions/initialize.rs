use anyhow::Context;
use carbon_metrom_decoder::instructions::Initialize;

use crate::processor::ProcessorContext;

pub async fn handle_initialize<'a>(
    context: ProcessorContext<'a>,
    instruction: Initialize,
) -> anyhow::Result<()> {
    tracing::info!("Processing initialize event");

    context
        .db
        .insert_metrom(
            context.chain_id,
            &context.metadata.transaction_metadata,
            context.program_id,
            instruction.fee,
        )
        .await
        .context("Could not insert transaction entity in the database")?;

    tracing::info!("Initialize event successfully processed");

    Ok(())
}
