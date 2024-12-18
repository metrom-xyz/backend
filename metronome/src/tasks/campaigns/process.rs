mod distributor;
mod updates_processor;

use std::sync::Arc;

use alloy::primitives::B256;
use chrono::NaiveDateTime;
use distributor::NewDistributorError;
use futures::TryFutureExt;
use metrom_commons::types::amm::Amm;
use thiserror::Error;
use tokio::task::JoinSet;
use updates_processor::concentrated_liquidity::ConcentratedLiquidityUpdatesProcessor;
use updates_processor::concentrated_liquidity::NewConcentratedLiquidityUpdatesProcessorError;
use updates_processor::full_range_liquidity::FullRangeLiquidityUpdatesProcessor;
use updates_processor::UpdatesProcessor;

use crate::{
    amms_registry::{AmmInfo, AmmsRegistry, AmmsRegistryError},
    db::{
        campaigns::{
            GetProcessableCampaignsError, Position, ProcessableCampaign,
            SaveProcessedCampaignsError,
        },
        ReadDbError,
    },
    subgraph::{
        BlocksSubgraphClient, FetchBlockAtError, FetchInitialCampaignPositionsError,
        FetchPoolTickAtBlockError, FetchPoolUpdatesInRangeError,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessCampaignsError {
    #[error("Could not get prcoessable campaigns")]
    GetProcessableCampaigns(#[source] GetProcessableCampaignsError),
    #[error("Error while processing campaign {0}")]
    ProcessCampaign(B256, #[source] ProcessCampaignError),
}

#[tracing::instrument(
    skip_all,
    fields(timestamp = %to_timestamp)
)]
pub async fn process_campaigns(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amms_registry: Arc<AmmsRegistry>,
) -> Result<(), ProcessCampaignsError> {
    let processable_campaigns = db
        .get_processable_campaigns(chain_id, &to_timestamp)
        .await
        .map_err(ProcessCampaignsError::GetProcessableCampaigns)?;

    if !processable_campaigns.is_empty() {
        tracing::info!(
            "{} campaign(s) are in an processable state",
            processable_campaigns.len()
        );
    } else {
        tracing::info!("No processable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for campaign in processable_campaigns.into_iter() {
        let campaign_id = campaign.id;
        join_set.spawn(
            process_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                campaign,
                blocks_subgraph_client.clone(),
                amms_registry.clone(),
            )
            .map_err(move |err| ProcessCampaignsError::ProcessCampaign(campaign_id, err)),
        );
    }

    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    "An error occurred while joining a campaign processing task: {err:?}"
                );
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!("An error occurred in a campaign processing task: {err:?}");
                }
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum ProcessCampaignError {
    #[error("Could not get AMM info")]
    NoAmmInfo(#[source] AmmsRegistryError),
    #[error("Could not activate campaign")]
    ActivateCampaign(#[source] ActivateCampaignError),
    #[error("Could not get positions from database")]
    GetPositions(#[source] ReadDbError),
    #[error("Could not instantiate concentrated liquidity updates processor")]
    NewConcentratedLiquidityUpdatesProcessor(
        #[source] NewConcentratedLiquidityUpdatesProcessorError,
    ),
    #[error("Could not instantiate full range liquidity updates processor")]
    NewFullRangeLiquidityUpdatesProcessor(#[source] NewDistributorError),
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
async fn process_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableCampaign,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amms_registry: Arc<AmmsRegistry>,
) -> Result<(), ProcessCampaignError> {
    let amm_info = amms_registry
        .try_get(campaign.pool.dex.clone(), campaign.pool.amm)
        .map_err(ProcessCampaignError::NoAmmInfo)?;

    let (pool_updates_from_timestamp, positions) = if let Some(updated_at) = campaign.updated_at {
        (
            updated_at,
            db.get_campaign_positions(chain_id, campaign.id)
                .await
                .map_err(ProcessCampaignError::GetPositions)?,
        )
    } else {
        activate_campaign(&mut campaign, amm_info, blocks_subgraph_client.clone())
            .await
            .map_err(ProcessCampaignError::ActivateCampaign)?
    };

    let updating_to = to_timestamp.min(campaign.to);

    if pool_updates_from_timestamp == updating_to {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let campaign_pool_address = campaign.pool.address;

    let mut updates_processor: Box<dyn UpdatesProcessor> = match campaign.pool.amm {
        Amm::ConcentratedLiquidityV3 => Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                db.clone(),
                campaign,
                positions,
                updating_to,
                amm_info.staking_contracts.clone(),
            )
            .await
            .map_err(ProcessCampaignError::NewConcentratedLiquidityUpdatesProcessor)?,
        ),
        Amm::StableSwap => Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                chain_id,
                db.clone(),
                campaign,
                positions,
                updating_to,
                amm_info.staking_contracts.clone(),
            )
            .await
            .map_err(ProcessCampaignError::NewFullRangeLiquidityUpdatesProcessor)?,
        ),
    };

    let updates = amm_info
        .subgraph_client
        .fetch_pool_updates_in_range(
            campaign_pool_address,
            pool_updates_from_timestamp,
            to_timestamp,
        )
        .await
        .map_err(ProcessCampaignError::FetchPoolUpdatesInRange)?;

    for update in updates.into_iter() {
        updates_processor
            .process_update(update, &amm_info.staking_contracts)
            .map_err(ProcessCampaignError::ProcessUpdate)?;
    }

    let finalized_updates_bundle = updates_processor
        .finalize()
        .map_err(ProcessCampaignError::FinalizeUpdatesProcessor)?;

    db.save_processed_campaign(
        chain_id,
        finalized_updates_bundle.campaign,
        finalized_updates_bundle.distributions,
        finalized_updates_bundle.positions,
        finalized_updates_bundle.kpi_measurement,
    )
    .await
    .map_err(ProcessCampaignError::UpdateDatabase)
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ActivateCampaignError {
    #[error("Could not fetch campaign's activation block")]
    FetchActivationBlock(#[source] FetchBlockAtError),
    #[error("Could not fetch campaign pool's tick at activation block")]
    FetchPoolTick(#[source] FetchPoolTickAtBlockError),
    #[error("Could not fetch campaign positions at activation block")]
    FetchPositions(#[source] FetchInitialCampaignPositionsError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id))]
async fn activate_campaign(
    campaign: &mut ProcessableCampaign,
    amm_info: &AmmInfo,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
) -> Result<(NaiveDateTime, Vec<Position>), ActivateCampaignError> {
    tracing::info!("Activating campaign");

    let campaign_activation_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .await
        .map_err(ActivateCampaignError::FetchActivationBlock)?;

    let pool_tick = amm_info
        .subgraph_client
        .fetch_pool_tick_at_block(campaign_activation_block.number, campaign.pool.address)
        .await
        .map_err(ActivateCampaignError::FetchPoolTick)?;
    campaign.pool.tick = pool_tick;

    let positions = amm_info
        .subgraph_client
        .fetch_initial_campaign_positions(campaign_activation_block.number, campaign.pool.address)
        .await
        .map_err(ActivateCampaignError::FetchPositions)?;

    campaign.updated_at = Some(campaign.from);

    Ok((campaign_activation_block.timestamp, positions))
}
