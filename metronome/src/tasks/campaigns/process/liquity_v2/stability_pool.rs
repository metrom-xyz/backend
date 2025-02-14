use std::{collections::hash_map::Entry, sync::Arc};

use alloy::primitives::{Address, BigIntConversionError, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::liquity_v2::LiquityV2Target;
use thiserror::Error;
use tracing::Instrument;

use crate::{
    db::{campaigns::process::SaveProcessedCampaignsError, ReadDbError},
    liquity_v2s_registry::{LiquityV2sRegistry, LiquityV2sRegistryError},
    subgraph::{
        liquity_v2::{FetchLiquityV2PositionsAtBlockError, FetchUpdatesInRangeError},
        BlocksSubgraphClient, FetchBlockAtError,
    },
    types::{
        campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
        positions::{LiquityV2DebtPosition, UpdatedPositions},
        updates::LiquityV2StabilityPoolUpdate,
    },
};

use super::{
    super::{
        distribution_period::{process_distribution_period, ProcessDistributionPeriodError},
        distributor::{DistributeError, FinalizedDistributionsBundle},
        updates_processor::UpdatesProcessor,
    },
    debt::LiquityV2UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not distribute rewards")]
    Distribute(#[source] DistributeError<LiquityV2Target, LiquityV2DebtPosition>),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to remove from non existing position")]
    NegativeRemove(#[source] BigIntConversionError),
    #[error("Tried to remove more than allowed on position")]
    RemoveMoreThanAllowed,
}

// We can reuse the same debt position struct and the same updates processor here as
// with the debt stuff. For the position struct, its schema is the exact same. What we
// will do is write a different implementation that works with stability pool updates.
// The debt is the weight and instead of representing the minted debt from a trove,
// in this case we're representing a deposit by an account in the stability pool.
// In both cases `debt` can be used as the weight for the position as-is.

impl UpdatesProcessor<LiquityV2Target, LiquityV2DebtPosition, LiquityV2StabilityPoolUpdate>
    for LiquityV2UpdatesProcessor
{
    fn process_update(
        &mut self,
        update: LiquityV2StabilityPoolUpdate,
        _: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.0
            .distribute(update.timestamp)
            .map_err(ProcessUpdateError::Distribute)?;

        let position_id = update.position_id;
        match self.0.position(position_id.clone()) {
            Entry::Occupied(mut entry) => {
                let position = entry.get_mut();
                let absolute_delta: U256 = update
                    .delta
                    .abs()
                    .try_into()
                    .map_err(|err| ProcessUpdateError::InvalidDelta(update.delta, err))?;
                if update.delta.is_negative() {
                    position.debt = position
                        .debt
                        .checked_sub(absolute_delta)
                        .ok_or(ProcessUpdateError::RemoveMoreThanAllowed)?;
                } else {
                    position.debt += absolute_delta;
                }
            }
            Entry::Vacant(entry) => {
                if update.delta.is_negative() {
                    tracing::warn!(
                        "Tried to apply a negative delta on empty position with id {}",
                        position_id
                    );
                } else {
                    let resolved_delta: U256 = update
                        .delta
                        .try_into()
                        .map_err(ProcessUpdateError::NegativeRemove)?;

                    entry.insert(LiquityV2DebtPosition {
                        id: position_id,
                        owner: update.owner,
                        debt: resolved_delta,
                    });
                }
            }
        };

        Ok(())
    }

    fn finalize(
        self: Box<Self>,
    ) -> Result<
        FinalizedDistributionsBundle<LiquityV2Target, LiquityV2DebtPosition>,
        Box<dyn std::error::Error + Send + Sync>,
    > {
        let finalized_bundle = self.0.finalize()?;

        Ok(FinalizedDistributionsBundle {
            campaign: finalized_bundle.campaign,
            distributions: finalized_bundle.distributions,
            kpi_measurement: finalized_bundle.kpi_measurement,
            positions: finalized_bundle.positions,
        })
    }
}

#[derive(Error, Debug)]
pub enum ProcessLiquityV2StabilityPoolCampaignError {
    #[error("Unsupported Liquity v2 brand")]
    NoLiquityInfo(#[source] LiquityV2sRegistryError),
    #[error("Could not get positions from database")]
    GetPositions(#[source] ReadDbError),
    #[error("Could not fetch campaign's activation block")]
    FetchActivationBlock(#[source] FetchBlockAtError),
    #[error("Could not fetch campaign positions at activation block")]
    FetchPositions(#[source] FetchLiquityV2PositionsAtBlockError),
    #[error("Could not process distribution period")]
    GetDistributionPeriod(#[source] ProcessDistributionPeriodError),
    #[error("Could not fetch the on-chain events in range")]
    FetchDebtChangesInRange(#[source] FetchUpdatesInRangeError),
    #[error("Could not process an on-chain event")]
    ProcessUpdate(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not finalize the on-chain updates processor")]
    FinalizeUpdatesProcessor(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] SaveProcessedCampaignsError),
}

#[allow(clippy::too_many_arguments)]
pub async fn process_liquity_v2_stability_pool_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<LiquityV2Target>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    liquity_v2s_registry: Arc<LiquityV2sRegistry>,
) -> Result<(), ProcessLiquityV2StabilityPoolCampaignError> {
    let liquity_v2_info = liquity_v2s_registry
        .try_get(campaign.target.brand.clone())
        .map_err(ProcessLiquityV2StabilityPoolCampaignError::NoLiquityInfo)?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_liquity_v2_debt_positions(chain_id, campaign.id)
            .in_current_span()
            .await
            .map_err(ProcessLiquityV2StabilityPoolCampaignError::GetPositions)?
    } else {
        let campaign_activation_block = blocks_subgraph_client
            .fetch_block_at(campaign.from)
            .in_current_span()
            .await
            .map_err(ProcessLiquityV2StabilityPoolCampaignError::FetchActivationBlock)?;

        let positions = liquity_v2_info
            .subgraph_client
            .fetch_stability_pool_positions_at_block(
                campaign_activation_block.number,
                campaign.target.collateral_address,
            )
            .in_current_span()
            .await
            .map_err(ProcessLiquityV2StabilityPoolCampaignError::FetchPositions)?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)
        .map_err(ProcessLiquityV2StabilityPoolCampaignError::GetDistributionPeriod)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let collateral = campaign.target.collateral_address;

    let mut updates_processor = Box::new(
        LiquityV2UpdatesProcessor::new(campaign, distribution_period, positions)
            .in_current_span()
            .await,
    );

    let updates = liquity_v2_info
        .subgraph_client
        .fetch_stability_pool_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            collateral,
        )
        .in_current_span()
        .await
        .map_err(ProcessLiquityV2StabilityPoolCampaignError::FetchDebtChangesInRange)?;

    for update in updates.into_iter() {
        updates_processor
            .process_update(update, &[])
            .map_err(ProcessLiquityV2StabilityPoolCampaignError::ProcessUpdate)?;
    }

    let finalized_updates_bundle = <self::LiquityV2UpdatesProcessor as UpdatesProcessor<
        LiquityV2Target,
        LiquityV2DebtPosition,
        LiquityV2StabilityPoolUpdate,
    >>::finalize(updates_processor)
    .map_err(ProcessLiquityV2StabilityPoolCampaignError::FinalizeUpdatesProcessor)?;

    db.save_processed_campaign(
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::LiquityV2StabilityPool(
                finalized_updates_bundle.campaign.target,
            ),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::LiquityV2StabilityPool(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
    .map_err(ProcessLiquityV2StabilityPoolCampaignError::UpdateDatabase)
}
