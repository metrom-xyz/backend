use anyhow::Context;

use crate::processor::ProcessorContext;

pub async fn handle_set_minimum_token_rate<'a>(
    context: ProcessorContext<'a>,
    minimum_rate: u64,
    reward: bool,
) -> anyhow::Result<()> {
    tracing::info!("Processing set minimum token rate event");

    context
        .db
        .upsert_whitelisted_token(
            context.chain_adapter_client,
            context.chain_id,
            context.program_id,
            context.instruction.accounts[2].pubkey.to_bytes(),
            minimum_rate,
            reward,
        )
        .await
        .context("Could not upsert whitelisted token entity in the database")?;

    tracing::info!("Set minimum whitelisted token rate event successfully processed");

    Ok(())
}
