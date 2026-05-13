use anyhow::Context;
use carbon_metrom_decoder::instructions::CreateRewardsCampaign;

use crate::{db::campaigns::RewardsCampaign, processor::ProcessorContext};

pub async fn handle_create_rewards_campaign<'a>(
    context: ProcessorContext<'a>,
    instruction: CreateRewardsCampaign,
) -> anyhow::Result<()> {
    tracing::info!("Processing create rewards campaign event");

    let fee = context.db.get_metrom_fee(context.chain_id).await?;
    let fee_amount = instruction.reward_amount * fee as u64 / 1_000_000;

    context
        .db
        .insert_rewards_campaign(
            context.chain_id,
            context.chain_adapter_client,
            context.program_id,
            &context.metadata.transaction_metadata,
            context.metadata.index,
            RewardsCampaign {
                id: context.instruction.accounts[3].pubkey.to_bytes(),
                owner: context.instruction.accounts[0].pubkey.to_bytes(),
                from: instruction.from,
                to: instruction.to,
                kind: instruction.kind as i32,
                data: instruction.data,
                specification_hash: instruction.specification_hash,
                token: context.instruction.accounts[2].pubkey.to_bytes(),
                reward_amount: instruction.reward_amount - fee_amount,
                fee_amount,
            },
        )
        .await
        .context("Could not insert rewards campaign entity in the database")?;

    tracing::info!("Create rewards campaign event successfully processed");

    Ok(())
}
