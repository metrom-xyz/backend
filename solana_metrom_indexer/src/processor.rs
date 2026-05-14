use std::sync::Arc;

use anyhow::Context;
use carbon_core::{
    datasource::BlockDetails,
    error::{CarbonResult, Error},
    instruction::{DecodedInstruction, InstructionMetadata, InstructionProcessorInputType},
    metrics::MetricsCollection,
    processor::Processor,
};
use carbon_metrom_decoder::instructions::MetromInstruction;
use chrono::DateTime;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use tokio_util::sync::CancellationToken;

use crate::{
    db::{BatchDb, Db},
    instructions::{
        accept_campaign_ownership::handle_accept_campaign_ownership,
        claim_reward::handle_claim_reward, create_points_campaign::handle_create_points_campaign,
        create_rewards_campaign::handle_create_rewards_campaign,
        distribute_reward::handle_distribute_reward, initialize::handle_initialize,
        whitelisted_tokens::handle_set_minimum_token_rate,
    },
};

pub struct ProcessorContext<'a> {
    pub chain_id: i32,
    pub db: &'a BatchDb,
    pub chain_adapter_client: &'a ChainAdapterClient,
    pub metadata: InstructionMetadata,
    pub instruction: DecodedInstruction<MetromInstruction>,
    pub program_id: Address,
}

pub struct MetromInstructionProcessor {
    chain_id: i32,
    db: Arc<Db>,
    chain_adapter_client: ChainAdapterClient,
    cancel: CancellationToken,
}

impl MetromInstructionProcessor {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        chain_adapter_client: ChainAdapterClient,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            chain_id,
            db,
            chain_adapter_client,
            cancel,
        }
    }

    async fn process_inner(
        &self,
        input: InstructionProcessorInputType<MetromInstruction>,
    ) -> anyhow::Result<()> {
        let (metadata, instruction, _nested_instructions, _) = input;

        let slot = metadata.transaction_metadata.slot;
        let block_time = metadata
            .transaction_metadata
            .block_time
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .map(|dt| dt.naive_utc());

        let mut batch_db = self.db.begin_indexing().await?;

        let result = async {
            let context = ProcessorContext {
                chain_id: self.chain_id,
                db: &batch_db,
                chain_adapter_client: &self.chain_adapter_client,
                metadata,
                instruction: instruction.clone(),
                program_id: Address::B256(instruction.program_id.to_bytes().into()),
            };

            match instruction.data {
                MetromInstruction::Initialize(instruction) => {
                    handle_initialize(context, instruction).await?;
                }
                MetromInstruction::CreateRewardsCampaign(instruction) => {
                    handle_create_rewards_campaign(context, instruction).await?;
                }
                MetromInstruction::CreatePointsCampaign(instruction) => {
                    handle_create_points_campaign(context, instruction).await?;
                }
                MetromInstruction::SetMinimumRewardTokenRate(instruction) => {
                    handle_set_minimum_token_rate(context, instruction.minimum_rate, true).await?;
                }
                MetromInstruction::SetMinimumFeeTokenRate(instruction) => {
                    handle_set_minimum_token_rate(context, instruction.minimum_rate, false).await?;
                }
                MetromInstruction::AcceptCampaignOwnership(_) => {
                    handle_accept_campaign_ownership(context).await?;
                }
                MetromInstruction::ClaimReward(instruction) => {
                    handle_claim_reward(context, instruction).await?;
                }
                MetromInstruction::DistributeRewards(instruction) => {
                    handle_distribute_reward(context, instruction).await?;
                }
                _ => {}
            }

            if let Some(block_time) = block_time {
                batch_db
                    .update_checkpointing(self.chain_id, slot, block_time)
                    .await
                    .with_context(|| {
                        format!(
                            "Could not update checkpoint with slot {slot} and timestamp {block_time}",
                        )
                    })?;
            } else {
                tracing::warn!(
                    "Skipping checkpoint update for slot {slot}: block time is unknown"
                );
            }

            anyhow::Ok(())
        }
        .await;

        match result {
            Ok(()) => batch_db
                .commit()
                .await
                .context("Could not commit batch DB")?,
            Err(err) => {
                if let Err(rb_err) = batch_db.rollback().await {
                    tracing::error!("Could not rollback batch DB after error: {rb_err:?}");
                }
                return Err(err);
            }
        }

        Ok(())
    }
}

#[async_trait::async_trait]
impl Processor for MetromInstructionProcessor {
    type InputType = InstructionProcessorInputType<MetromInstruction>;

    async fn process(
        &mut self,
        input: Self::InputType,
        _: Arc<MetricsCollection>,
    ) -> CarbonResult<()> {
        match self.process_inner(input).await {
            Ok(()) => Ok(()),
            Err(err) => {
                tracing::error!("Fatal error while processing instruction, cancelling pipeline: {err:?}");
                self.cancel.cancel();
                Err(Error::Custom(err.to_string()))
            }
        }
    }
}

pub struct MetromBlockDetailsProcessor {
    chain_id: i32,
    db: Arc<Db>,
    cancel: CancellationToken,
}

impl MetromBlockDetailsProcessor {
    pub fn new(chain_id: i32, db: Arc<Db>, cancel: CancellationToken) -> Self {
        Self {
            chain_id,
            db,
            cancel,
        }
    }
}

#[async_trait::async_trait]
impl Processor for MetromBlockDetailsProcessor {
    type InputType = BlockDetails;

    async fn process(
        &mut self,
        input: Self::InputType,
        _: Arc<MetricsCollection>,
    ) -> CarbonResult<()> {
        if self.cancel.is_cancelled() {
            tracing::warn!(
                "Skipping block details checkpoint for slot {}: pipeline is cancelled",
                input.slot
            );
            return Ok(());
        }
        let Some(block_time) = input
            .block_time
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .map(|dt| dt.naive_utc())
        else {
            tracing::warn!(
                "Skipping block details checkpoint for slot {}: block time is unknown",
                input.slot
            );
            return Ok(());
        };
        if let Err(err) = self
            .db
            .update_checkpointing(self.chain_id, input.slot, block_time)
            .await
        {
            tracing::error!(
                "Fatal error while updating checkpoint, cancelling pipeline: {err:?}"
            );
            self.cancel.cancel();
            return Err(Error::Custom(err.to_string()));
        }
        tracing::info!(
            "Updated checkpoint to slot {} and timestamp {}",
            input.slot,
            block_time
        );
        Ok(())
    }
}
