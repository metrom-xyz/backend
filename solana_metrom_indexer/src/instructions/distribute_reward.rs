use anyhow::Context;
use carbon_metrom_decoder::instructions::DistributeRewards;

use crate::processor::ProcessorContext;

pub async fn handle_distribute_reward<'a>(
    context: ProcessorContext<'a>,
    instruction: DistributeRewards,
) -> anyhow::Result<()> {
    tracing::info!("Processing distribute reward event");

    context
        .db
        .insert_distribute_reward_event(
            context.chain_id,
            &context.metadata.transaction_metadata,
            context.metadata.index,
            context.program_id,
            context.instruction.accounts[2].pubkey.to_bytes(),
            instruction.root,
            instruction.data_hash,
        )
        .await
        .context("Could not insert distribute reward event entity in the database")?;

    tracing::info!("Distribute reward event successfully processed");

    Ok(())
}
