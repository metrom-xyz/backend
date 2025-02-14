use std::{collections::hash_map::Entry, sync::Arc};

use alloy::primitives::{Address, BigIntConversionError, Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::liquity_v2::LiquityV2Target;
use thiserror::Error;
use tracing::Instrument;

use crate::{
    constants::ONE_MILLION,
    db::{campaigns::process::SaveProcessedCampaignsError, ReadDbError},
    liquity_v2s_registry::{LiquityV2sRegistry, LiquityV2sRegistryError},
    subgraph::{
        liquity_v2::{FetchLiquityV2PositionsAtBlockError, FetchUpdatesInRangeError},
        BlocksSubgraphClient, FetchBlockAtError,
    },
    types::{
        campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
        positions::{LiquityV2DebtPosition, UpdatedPositions},
        updates::{LiquityV2MintedDebtUpdate, LiquityV2MintedDebtUpdatePayload},
    },
};

use super::super::{
    distribution_period::{
        process_distribution_period, DistributionPeriod, ProcessDistributionPeriodError,
    },
    distributor::{
        DistributablePosition, DistributeError, Distributor, FinalizedDistributionsBundle,
        ProcessedKpi,
    },
    updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl DistributablePosition<LiquityV2Target> for LiquityV2DebtPosition {
    type Id = Bytes;

    fn id(&self) -> Self::Id {
        self.id.clone()
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _: &ProcessableTargetedCampaign<LiquityV2Target>,
    ) -> Result<U256, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.debt)
    }
}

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

pub struct LiquityV2UpdatesProcessor(pub Distributor<LiquityV2Target, LiquityV2DebtPosition>);

impl LiquityV2UpdatesProcessor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<LiquityV2Target>,
        distribution_period: DistributionPeriod,
        positions: Vec<LiquityV2DebtPosition>,
    ) -> Self {
        Self(
            Distributor::new(
                campaign,
                distribution_period,
                positions,
                vec![],
                ProcessedKpi {
                    distributable_percentage: ONE_MILLION,
                    measurement: None,
                },
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<LiquityV2Target, LiquityV2DebtPosition, LiquityV2MintedDebtUpdate>
    for LiquityV2UpdatesProcessor
{
    fn process_update(
        &mut self,
        update: LiquityV2MintedDebtUpdate,
        _: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.0
            .distribute(update.timestamp)
            .map_err(ProcessUpdateError::Distribute)?;

        let position_id = update.position_id;

        match update.payload {
            LiquityV2MintedDebtUpdatePayload::DebtChange { owner, delta } => {
                match self.0.position(position_id.clone()) {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();
                        let absolute_delta: U256 = delta
                            .abs()
                            .try_into()
                            .map_err(|err| ProcessUpdateError::InvalidDelta(delta, err))?;
                        if delta.is_negative() {
                            position.debt = position
                                .debt
                                .checked_sub(absolute_delta)
                                .ok_or(ProcessUpdateError::RemoveMoreThanAllowed)?;
                        } else {
                            position.debt += absolute_delta;
                        }
                    }
                    Entry::Vacant(entry) => {
                        if delta.is_negative() {
                            tracing::warn!(
                                "Tried to apply a negative delta on empty position with id {}",
                                position_id
                            );
                        } else {
                            let resolved_delta: U256 = delta
                                .try_into()
                                .map_err(ProcessUpdateError::NegativeRemove)?;

                            entry.insert(LiquityV2DebtPosition {
                                id: position_id,
                                owner,
                                debt: resolved_delta,
                            });
                        }
                    }
                };
            }
            LiquityV2MintedDebtUpdatePayload::TroveTransfer { to } => {
                if let Entry::Occupied(entry) = self.0.position(position_id) {
                    entry.into_mut().owner = to;
                }
            }
        }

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
pub enum ProcessLiquityV2DebtCampaignError {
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
pub async fn process_liquity_v2_debt_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<LiquityV2Target>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    liquity_v2s_registry: Arc<LiquityV2sRegistry>,
) -> Result<(), ProcessLiquityV2DebtCampaignError> {
    let liquity_v2_info = liquity_v2s_registry
        .try_get(campaign.target.brand.clone())
        .map_err(ProcessLiquityV2DebtCampaignError::NoLiquityInfo)?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_liquity_v2_debt_positions(chain_id, campaign.id)
            .in_current_span()
            .await
            .map_err(ProcessLiquityV2DebtCampaignError::GetPositions)?
    } else {
        let campaign_activation_block = blocks_subgraph_client
            .fetch_block_at(campaign.from)
            .in_current_span()
            .await
            .map_err(ProcessLiquityV2DebtCampaignError::FetchActivationBlock)?;

        let positions = liquity_v2_info
            .subgraph_client
            .fetch_minted_debt_positions_at_block(
                campaign_activation_block.number,
                campaign.target.collateral_address,
            )
            .in_current_span()
            .await
            .map_err(ProcessLiquityV2DebtCampaignError::FetchPositions)?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)
        .map_err(ProcessLiquityV2DebtCampaignError::GetDistributionPeriod)?;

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
        .fetch_minted_debt_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            collateral,
        )
        .in_current_span()
        .await
        .map_err(ProcessLiquityV2DebtCampaignError::FetchDebtChangesInRange)?;

    for update in updates.into_iter() {
        updates_processor
            .process_update(update, &[])
            .map_err(ProcessLiquityV2DebtCampaignError::ProcessUpdate)?;
    }

    let finalized_updates_bundle = <self::LiquityV2UpdatesProcessor as UpdatesProcessor<
        LiquityV2Target,
        LiquityV2DebtPosition,
        LiquityV2MintedDebtUpdate,
    >>::finalize(updates_processor)
    .map_err(ProcessLiquityV2DebtCampaignError::FinalizeUpdatesProcessor)?;

    db.save_processed_campaign(
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::LiquityV2Debt(finalized_updates_bundle.campaign.target),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::LiquityV2Debt(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
    .map_err(ProcessLiquityV2DebtCampaignError::UpdateDatabase)
}
