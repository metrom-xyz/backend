mod updates_processor;

use std::sync::Arc;

use alloy::primitives::B256;
use chrono::NaiveDateTime;
use futures::TryFutureExt;
use metrom_commons::types::amm::Amm;
use metrom_commons::types::merkle_tree::RewardAssignment;
use metrom_resolver_client::ResolverClient;
use thiserror::Error;
use tokio::task::JoinSet;
use updates_processor::concentrated_liquidity::ConcentratedLiquidityUpdatesProcessor;
use updates_processor::full_range_liquidity::{
    FullRangeLiquidityUpdatesProcessor, NewFullRangeLiquidityUpdatesProcessorError,
};
use updates_processor::{
    concentrated_liquidity::NewConcentratedLiquidityUpdatesProcessorError,
    PeriodRewardPercentageError,
};

use crate::{
    db::{
        campaigns::{Position, ProcessableCampaign, Reward, SaveProcessedCampaignsError},
        ReadDbError,
    },
    subgraph::{
        AmmSubgraphClient, AmmSubgraphClients, BlocksSubgraphClient,
        ConcentratedLiquidityAmmSubgraphClient, FetchBlockAtError, FetchPoolTickAtBlockError,
        SubgraphClientsError,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessCampaignsError {
    #[error("Could not get prcoessable campaigns")]
    GetProcessableCampaigns(#[source] ReadDbError),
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
    amm_subgraph_clients: Arc<AmmSubgraphClients>,
    resolver: Arc<ResolverClient>,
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
                amm_subgraph_clients.clone(),
                resolver.clone(),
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
    #[error("Could not activate campaign")]
    ActivateCampaign(#[source] ActivateCampaignError),
    #[error("Could not get positions from database")]
    GetPositions(#[source] ReadDbError),
    #[error("Could not fetch campaign rewards from the database")]
    FetchRewards(#[source] ReadDbError),
    #[error("Could not fetch and process the on-chain events in range")]
    FetchAndProcessCampaignUpdatesInRange(#[source] FetchAndProcessCampaignUpdatesInRangeError),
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
    amm_subgraph_clients: Arc<AmmSubgraphClients>,
    resolver: Arc<ResolverClient>,
) -> Result<(), ProcessCampaignError> {
    let (pool_updates_from_timestamp, positions) = if let Some(updated_at) = campaign.updated_at {
        (
            updated_at,
            db.get_campaign_positions(chain_id, campaign.id)
                .await
                .map_err(ProcessCampaignError::GetPositions)?,
        )
    } else {
        activate_campaign(
            &mut campaign,
            amm_subgraph_clients.clone(),
            blocks_subgraph_client.clone(),
        )
        .await
        .map_err(ProcessCampaignError::ActivateCampaign)?
    };

    let update_to = to_timestamp.min(campaign.to);

    if pool_updates_from_timestamp == update_to {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let rewards = db
        .get_campaign_rewards(chain_id, campaign.id)
        .await
        .map_err(ProcessCampaignError::FetchRewards)?;

    let (updated_campaign, updated_positions, reward_assignments) =
        fetch_and_process_campaign_updates_in_range(
            chain_id,
            campaign,
            rewards,
            positions,
            pool_updates_from_timestamp,
            to_timestamp,
            resolver,
            amm_subgraph_clients,
        )
        .await
        .map_err(ProcessCampaignError::FetchAndProcessCampaignUpdatesInRange)?;

    db.save_processed_campaign(
        chain_id,
        updated_campaign,
        reward_assignments,
        updated_positions,
    )
    .await
    .map_err(ProcessCampaignError::UpdateDatabase)
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ActivateCampaignError {
    #[error("Could not fetch campaign's activation block")]
    FetchActivationBlock(#[source] FetchBlockAtError),
    #[error("Could not get subgraph client")]
    NoSubgraphClient(#[source] SubgraphClientsError),
    #[error("Could not fetch campaign pool's tick at activation block")]
    FetchPoolTick(#[source] FetchPoolTickAtBlockError),
    #[error("Could not fetch campaign positions at activation block")]
    FetchPositions(#[source] FetchInitialCampaignPositionsError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id))]
async fn activate_campaign(
    campaign: &mut ProcessableCampaign,
    amm_subgraph_clients: Arc<AmmSubgraphClients>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
) -> Result<(NaiveDateTime, Vec<Position>), ActivateCampaignError> {
    tracing::info!("Activating campaign");

    let campaign_activation_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .await
        .map_err(ActivateCampaignError::FetchActivationBlock)?;

    if campaign.amm == Amm::ConcentratedLiquidityV3 {
        let pool_tick = amm_subgraph_clients
            .try_get_concentrated_liquidity_v3(campaign.dex.clone())
            .map_err(ActivateCampaignError::NoSubgraphClient)?
            .fetch_pool_tick_at_block(campaign_activation_block.number, campaign.pool_address)
            .await
            .map_err(ActivateCampaignError::FetchPoolTick)?;
        campaign.tick = Some(pool_tick);
    }

    let positions = fetch_campaign_positions_at_block(
        campaign,
        campaign_activation_block.number,
        amm_subgraph_clients.clone(),
    )
    .await
    .map_err(ActivateCampaignError::FetchPositions)?;

    campaign.updated_at = Some(campaign.from);

    Ok((campaign_activation_block.timestamp, positions))
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum FetchInitialCampaignPositionsError {
    #[error("Could not get subgraph client")]
    NoSubgraphClient(#[source] SubgraphClientsError),
    #[error("Could not fetch campaign pool's tick at activation block")]
    Fetch(#[source] crate::subgraph::FetchInitialCampaignPositionsError),
}

pub async fn fetch_campaign_positions_at_block(
    campaign: &mut ProcessableCampaign,
    block_number: i64,
    amm_subgraph_clients: Arc<AmmSubgraphClients>,
) -> Result<Vec<Position>, FetchInitialCampaignPositionsError> {
    match campaign.amm {
        Amm::ConcentratedLiquidityV3 => amm_subgraph_clients
            .try_get_concentrated_liquidity_v3(campaign.dex.clone())
            .map_err(FetchInitialCampaignPositionsError::NoSubgraphClient)?
            .fetch_initial_campaign_positions(
                block_number,
                campaign.pool_address,
                campaign
                    .specification
                    .as_ref()
                    .and_then(|spec| spec.whitelist.as_ref()),
                campaign
                    .specification
                    .as_ref()
                    .and_then(|spec| spec.blacklist.as_ref()),
            )
            .await
            .map_err(FetchInitialCampaignPositionsError::Fetch),
        Amm::StableSwap2 => amm_subgraph_clients
            .try_get_stable_swap_2(campaign.dex.clone())
            .map_err(FetchInitialCampaignPositionsError::NoSubgraphClient)?
            .fetch_initial_campaign_positions(
                block_number,
                campaign.pool_address,
                campaign
                    .specification
                    .as_ref()
                    .and_then(|spec| spec.whitelist.as_ref()),
                campaign
                    .specification
                    .as_ref()
                    .and_then(|spec| spec.blacklist.as_ref()),
            )
            .await
            .map_err(FetchInitialCampaignPositionsError::Fetch),
        Amm::StableSwap3 => amm_subgraph_clients
            .try_get_stable_swap_3(campaign.dex.clone())
            .map_err(FetchInitialCampaignPositionsError::NoSubgraphClient)?
            .fetch_initial_campaign_positions(
                block_number,
                campaign.pool_address,
                campaign
                    .specification
                    .as_ref()
                    .and_then(|spec| spec.whitelist.as_ref()),
                campaign
                    .specification
                    .as_ref()
                    .and_then(|spec| spec.blacklist.as_ref()),
            )
            .await
            .map_err(FetchInitialCampaignPositionsError::Fetch),
    }
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum FetchAndProcessCampaignUpdatesInRangeError {
    #[error("Could not get subgraph client")]
    NoSubgraphClient(#[source] SubgraphClientsError),
    #[error("Could not instantiate concentrated liquiditry updates processor")]
    NewConcentratedLiquidityCampaignUpdatesProcessor(
        #[source] NewConcentratedLiquidityUpdatesProcessorError,
    ),
    #[error("Could not instantiate full range liquiditry updates processor")]
    NewFullRangeLiquidityCampaignUpdatesProcessor(
        #[source] NewFullRangeLiquidityUpdatesProcessorError,
    ),
    #[error("Could not fetch campaign pool's tick at activation block")]
    Fetch(#[source] crate::subgraph::FetchPoolUpdatesInRangeError),
    #[error("Could not process concentrated liquidity pool update")]
    ConcentratedLiquidityProcessUpdate(
        #[source] updates_processor::concentrated_liquidity::ProcessUpdateError,
    ),
    #[error("Could not process full range liquidity pool update")]
    FullRangeLiquidityProcessUpdate(
        #[source] updates_processor::full_range_liquidity::ProcessUpdateError,
    ),
    #[error("Could not finalize updates processor")]
    Finalize(#[source] PeriodRewardPercentageError),
}

#[allow(clippy::too_many_arguments)]
pub async fn fetch_and_process_campaign_updates_in_range(
    chain_id: i32,
    campaign: ProcessableCampaign,
    rewards: Vec<Reward>,
    positions: Vec<Position>,
    from: NaiveDateTime,
    to: NaiveDateTime,
    resolver: Arc<ResolverClient>,
    amm_subgraph_clients: Arc<AmmSubgraphClients>,
) -> Result<
    (ProcessableCampaign, Vec<Position>, Vec<RewardAssignment>),
    FetchAndProcessCampaignUpdatesInRangeError,
> {
    let dex = campaign.dex.clone();
    let pool_address = campaign.pool_address;
    let whitelist = campaign
        .specification
        .as_ref()
        .and_then(|spec| spec.whitelist.clone());
    let blacklist = campaign
        .specification
        .as_ref()
        .and_then(|spec| spec.blacklist.clone());

    match campaign.amm {
        Amm::ConcentratedLiquidityV3 => {
            let mut updates_processor = ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                resolver.clone(),
                campaign,
                rewards,
                positions,
                to,
            )
            .await
            .map_err(FetchAndProcessCampaignUpdatesInRangeError::NewConcentratedLiquidityCampaignUpdatesProcessor)?;

            let updates = amm_subgraph_clients
                .try_get_concentrated_liquidity_v3(dex.clone())
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::NoSubgraphClient)?
                .fetch_pool_updates_in_range(pool_address, from, to, whitelist, blacklist)
                .await
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::Fetch)?;

            for update in updates.into_iter() {
                updates_processor.process_update(update).map_err(
                    FetchAndProcessCampaignUpdatesInRangeError::ConcentratedLiquidityProcessUpdate,
                )?;
            }

            updates_processor
                .finalize()
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::Finalize)
        }
        Amm::StableSwap2 => {
            let mut updates_processor = FullRangeLiquidityUpdatesProcessor::new(
                chain_id,
                resolver.clone(),
                campaign,
                rewards,
                positions,
                to,
            )
            .await
            .map_err(FetchAndProcessCampaignUpdatesInRangeError::NewFullRangeLiquidityCampaignUpdatesProcessor)?;

            let updates = amm_subgraph_clients
                .try_get_stable_swap_2(dex.clone())
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::NoSubgraphClient)?
                .fetch_pool_updates_in_range(pool_address, from, to, whitelist, blacklist)
                .await
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::Fetch)?;

            for update in updates.into_iter() {
                updates_processor.process_update(update).map_err(
                    FetchAndProcessCampaignUpdatesInRangeError::FullRangeLiquidityProcessUpdate,
                )?;
            }

            updates_processor
                .finalize()
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::Finalize)
        }
        Amm::StableSwap3 => {
            let mut updates_processor = FullRangeLiquidityUpdatesProcessor::new(
                chain_id,
                resolver.clone(),
                campaign,
                rewards,
                positions,
                to,
            )
            .await
            .map_err(FetchAndProcessCampaignUpdatesInRangeError::NewFullRangeLiquidityCampaignUpdatesProcessor)?;

            let updates = amm_subgraph_clients
                .try_get_stable_swap_3(dex.clone())
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::NoSubgraphClient)?
                .fetch_pool_updates_in_range(pool_address, from, to, whitelist, blacklist)
                .await
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::Fetch)?;

            for update in updates.into_iter() {
                updates_processor.process_update(update).map_err(
                    FetchAndProcessCampaignUpdatesInRangeError::FullRangeLiquidityProcessUpdate,
                )?;
            }

            updates_processor
                .finalize()
                .map_err(FetchAndProcessCampaignUpdatesInRangeError::Finalize)
        }
    }
}
