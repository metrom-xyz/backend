mod updates_processor;

use std::sync::Arc;

use alloy::primitives::Address;
use chrono::NaiveDateTime;
use metrom_commons::{
    types::{
        amm::Amm,
        specification::{KpiGoal, Specification},
    },
    utils::f64_to_scaled_u256,
};
use thiserror::Error;
use updates_processor::{
    concentrated_liquidity::{
        ConcentratedLiquidityUpdatesProcessor, ConcentratedPositionFromPositionError,
    },
    stableswap::StableSwapLiquidityUpdatesProcessor,
};

use crate::{
    amms_registry::{AmmInfo, AmmsRegistry, AmmsRegistryError},
    constants::ONE_MILLION,
    db::{
        campaigns::{
            AmmPool, AmmPoolLiquidityPosition, KpiMeasurement, ProcessableCampaign,
            ProcessableCampaignTarget, SaveProcessedCampaignsError, TargetedProcessableCampaign,
            UpdatedPositions,
        },
        ReadDbError,
    },
    subgraph::{
        amms::{
            FetchInitialCampaignAmmPoolLiquidityPositionsError, FetchPoolTickAtBlockError,
            FetchPoolUpdatesInRangeError,
        },
        BlocksSubgraphClient, FetchBlockAtError,
    },
    types::AmmPoolUpdate,
};

use super::{
    distribution_period::{
        process_distribution_period, DistributionPeriod, ProcessDistributionPeriodError,
    },
    distributor::ProcessedKpi,
    updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessAmmPoolLiquidityCampaignError {
    #[error("Could not get AMM info")]
    NoAmmInfo(#[source] AmmsRegistryError),
    #[error("Could not activate campaign")]
    ActivateCampaign(#[source] ActivateAmmPoolLiquidityCampaignError),
    #[error("Could not get positions from database")]
    GetPositions(#[source] ReadDbError),
    #[error("Could not process distribution period")]
    GetDistributionPeriod(#[source] ProcessDistributionPeriodError),
    #[error("Could not process KPI")]
    ProcessKpi(#[source] ReadDbError),
    #[error("Could not instantiate concentrated liquidity updates processor")]
    NewConcentratedLiquidityUpdatesProcessor(#[source] ConcentratedPositionFromPositionError),
    #[error("Could not fetch the on-chain events in range")]
    FetchPoolUpdatesInRange(#[source] FetchPoolUpdatesInRangeError),
    #[error("Could not process an on-chain event")]
    ProcessUpdate(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not finalize the on-chain updates processor")]
    FinalizeUpdatesProcessor(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] SaveProcessedCampaignsError),
}

#[tracing::instrument(skip_all, fields(to_timestamp = %to_timestamp, campaign_id = %campaign.id))]
#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: TargetedProcessableCampaign<AmmPool>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amms_registry: Arc<AmmsRegistry>,
) -> Result<(), ProcessAmmPoolLiquidityCampaignError> {
    let amm_info = amms_registry
        .try_get(campaign.target.dex.clone(), campaign.target.amm)
        .map_err(ProcessAmmPoolLiquidityCampaignError::NoAmmInfo)?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_amm_pool_liquidity_positions(chain_id, campaign.id)
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::GetPositions)?
    } else {
        activate_campaign(&mut campaign, amm_info, blocks_subgraph_client.clone())
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::ActivateCampaign)?
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)
        .map_err(ProcessAmmPoolLiquidityCampaignError::GetDistributionPeriod)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let campaign_pool_address = campaign.target.address;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_id,
        campaign.target.address,
        distribution_period,
        campaign.specification.as_ref(),
    )
    .await
    .map_err(ProcessAmmPoolLiquidityCampaignError::ProcessKpi)?;

    let mut updates_processor: Box<
        dyn UpdatesProcessor<AmmPool, AmmPoolLiquidityPosition, AmmPoolUpdate>,
    > = match campaign.target.amm {
        Amm::ConcentratedLiquidityV3 => Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                positions,
                amm_info.staking_contracts.clone(),
                processed_kpi,
            )
            .await
            .map_err(
                ProcessAmmPoolLiquidityCampaignError::NewConcentratedLiquidityUpdatesProcessor,
            )?,
        ),
        Amm::StableSwap => Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                positions,
                amm_info.staking_contracts.clone(),
                processed_kpi,
            )
            .await
            .unwrap(),
        ),
    };

    let updates = amm_info
        .subgraph_client
        .fetch_pool_updates_in_range(
            campaign_pool_address,
            distribution_period.from,
            distribution_period.to,
        )
        .await
        .map_err(ProcessAmmPoolLiquidityCampaignError::FetchPoolUpdatesInRange)?;

    for update in updates.into_iter() {
        updates_processor
            .process_update(update, &amm_info.staking_contracts)
            .map_err(ProcessAmmPoolLiquidityCampaignError::ProcessUpdate)?;
    }

    let finalized_updates_bundle = updates_processor
        .finalize()
        .map_err(ProcessAmmPoolLiquidityCampaignError::FinalizeUpdatesProcessor)?;

    db.save_processed_campaign(
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableCampaignTarget::AmmPoolLiquidity(
                finalized_updates_bundle.campaign.target,
            ),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::AmmPoolLiquidity(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .await
    .map_err(ProcessAmmPoolLiquidityCampaignError::UpdateDatabase)
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ActivateAmmPoolLiquidityCampaignError {
    #[error("Could not fetch campaign's activation block")]
    FetchActivationBlock(#[source] FetchBlockAtError),
    #[error("Could not fetch campaign pool's tick at activation block")]
    FetchPoolTick(#[source] FetchPoolTickAtBlockError),
    #[error("Could not fetch campaign positions at activation block")]
    FetchPositions(#[source] FetchInitialCampaignAmmPoolLiquidityPositionsError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id))]
async fn activate_campaign(
    campaign: &mut TargetedProcessableCampaign<AmmPool>,
    amm_info: &AmmInfo,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
) -> Result<Vec<AmmPoolLiquidityPosition>, ActivateAmmPoolLiquidityCampaignError> {
    tracing::info!("Activating campaign");

    let campaign_activation_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .await
        .map_err(ActivateAmmPoolLiquidityCampaignError::FetchActivationBlock)?;

    let pool_tick = amm_info
        .subgraph_client
        .fetch_pool_tick_at_block(campaign_activation_block.number, campaign.target.address)
        .await
        .map_err(ActivateAmmPoolLiquidityCampaignError::FetchPoolTick)?;
    campaign.target.tick = pool_tick;

    let positions = amm_info
        .subgraph_client
        .fetch_initial_campaign_positions(campaign_activation_block.number, campaign.target.address)
        .await
        .map_err(ActivateAmmPoolLiquidityCampaignError::FetchPositions)?;

    campaign.updated_at = Some(campaign.from);

    Ok(positions)
}

pub async fn process_kpi(
    db: Arc<Db>,
    chain_id: i32,
    pool_address: Address,
    distribution_period: DistributionPeriod,
    specification: Option<&Specification>,
) -> Result<ProcessedKpi, ReadDbError> {
    if let Some(kpi) = specification.and_then(|specification| specification.kpi.as_ref()) {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
            chain_id,
            pool_address,
            distribution_period,
        )
        .await?;

        let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
        let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
        let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
        let distributable_percentage =
            f64_to_scaled_u256(minimum_payout_percentage + kpi_reached_percentage);

        Ok(ProcessedKpi {
            measurement: Some(KpiMeasurement {
                from: distribution_period.from,
                to: distribution_period.to,
                percentage: goal_reached_percentage,
            }),
            distributable_percentage,
        })
    } else {
        Ok(ProcessedKpi {
            measurement: None,
            distributable_percentage: ONE_MILLION,
        })
    }
}

async fn reached_goal_percentage(
    db: Arc<Db>,
    goal: &KpiGoal,
    chain_id: i32,
    pool_address: Address,
    distribution_period: DistributionPeriod,
) -> Result<f64, ReadDbError> {
    Ok(match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let average_tvl = db
                .get_average_amm_pool_tvl_in_range(
                    chain_id,
                    pool_address,
                    distribution_period.from,
                    distribution_period.to,
                )
                .await?;

            if let Some(average_tvl) = average_tvl {
                let total_range = upper_usd_target - lower_usd_target;
                let reached_range = average_tvl - lower_usd_target;
                reached_range / total_range
            } else {
                // Something went wrong here, as there is no average measurement... we
                // just distribute everything to LPs as a fallback
                1.0
            }
        }
    })
}
