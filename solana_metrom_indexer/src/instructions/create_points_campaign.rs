use anyhow::Context;
use carbon_metrom_decoder::instructions::CreatePointsCampaign;

use crate::{db::campaigns::PointsCampaign, processor::ProcessorContext};

pub async fn handle_create_points_campaign<'a>(
    context: ProcessorContext<'a>,
    instruction: CreatePointsCampaign,
) -> anyhow::Result<()> {
    tracing::info!("Processing create points campaign event");

    context
        .db
        .insert_points_campaign(
            context.chain_id,
            context.program_id,
            &context.metadata.transaction_metadata,
            context.metadata.index,
            PointsCampaign {
                id: context.instruction.accounts[3].pubkey.to_bytes(),
                owner: context.instruction.accounts[0].pubkey.to_bytes(),
                from: instruction.from,
                to: instruction.to,
                kind: instruction.kind as i32,
                data: instruction.data,
                specification_hash: instruction.specification_hash,
                points: instruction.points,
            },
        )
        .await
        .context("Could not insert points campaign entity in the database")?;

    tracing::info!("Create points campaign event successfully processed");

    Ok(())
}
