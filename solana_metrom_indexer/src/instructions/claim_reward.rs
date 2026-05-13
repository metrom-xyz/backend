use anyhow::Context;
use carbon_metrom_decoder::instructions::ClaimReward;

use crate::processor::ProcessorContext;

pub async fn handle_claim_reward<'a>(
    context: ProcessorContext<'a>,
    instruction: ClaimReward,
) -> anyhow::Result<()> {
    tracing::info!("Processing claim reward event");

    context
        .db
        .insert_claim_event(
            context.chain_adapter_client,
            context.chain_id,
            &context.metadata.transaction_metadata,
            context.metadata.index,
            context.program_id,
            context.instruction.accounts[2].pubkey.to_bytes(),
            context.instruction.accounts[4].pubkey.to_bytes(),
            instruction.amount,
            context.instruction.accounts[0].pubkey.to_bytes(),
        )
        .await
        .context("Could not insert claim event entity in the database")?;

    tracing::info!("Claim reward event successfully processed");

    Ok(())
}
