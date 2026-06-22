use anyhow::Context;
use carbon_metrom_decoder::instructions::ClaimReward;

use crate::{instructions::utils::transferred_amount, processor::ProcessorContext};

pub async fn handle_claim_reward<'a>(
    context: ProcessorContext<'a>,
    instruction: ClaimReward,
) -> anyhow::Result<()> {
    tracing::info!("Processing claim reward event");

    let amount = transferred_amount(&context.nested_instructions).unwrap_or_else(|| {
        tracing::warn!(
            "No SPL transfer found in claim reward; falling back to instruction amount {}",
            instruction.amount
        );
        instruction.amount
    });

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
            amount,
            context.instruction.accounts[0].pubkey.to_bytes(),
        )
        .await
        .context("Could not insert claim event entity in the database")?;

    tracing::info!("Claim reward event successfully processed");

    Ok(())
}
