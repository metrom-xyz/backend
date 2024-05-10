mod updater;
mod utils;

use chrono::NaiveDateTime;
#[cfg(feature = "cli")]
pub use position::update_position_weights;

use std::sync::Arc;

use futures::TryFutureExt;
use metrom_commons::{BigUint, Bytes32, Campaign, Pool, Position};
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use self::{
    updater::{
        CampaignStateUpdater, FinalizeError, NewCampaignStateUpdaterError, ProcessUpdateError,
    },
    utils::{resolve_amm_subgraph_client, ResolveAmmSubgraphClientError},
};
use crate::{
    db::{MetromDb, ReadDbError, WriteDbError},
    subgraph::{
        AmmSubgraphOps, BlocksSubgraphOps, FetchBlockAtError,
        FetchInitialCampaignPositionsAtBlockError, FetchPoolTickAtBlockError,
        FetchPoolUpdatesInRangeError,
    },
};

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("Could not get updatable campaigns")]
    GetUpdatableCampaigns(#[source] ReadDbError),
    #[error("Error while updating campaign {0}")]
    UpdateCampaign(Bytes32, #[source] UpdateCampaignError),
}

#[tracing::instrument(
    skip_all,
    fields(timestamp = %to_timestamp)
)]
pub async fn update<D: MetromDb, A: AmmSubgraphOps, B: BlocksSubgraphOps>(
    db: D,
    chain_id: BigUint,
    to_timestamp: NaiveDateTime,
    blocks_subgraph_client: Arc<B>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<(), UpdateError> {
    tracing::info!("Running updater");

    let updatable_campaign_and_pools = db
        .get_updatable_campaign_and_pools(&chain_id, &to_timestamp)
        .await
        .map_err(UpdateError::GetUpdatableCampaigns)?;

    if updatable_campaign_and_pools.len() > 0 {
        tracing::info!(
            "{} campaign(s) are in an updatable state",
            updatable_campaign_and_pools.len()
        );
    } else {
        tracing::info!("No updatable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for (updatable_campaign, updatable_pool) in updatable_campaign_and_pools.into_iter() {
        let updatable_campaign_id = updatable_campaign.id.clone();
        join_set.spawn(
            update_campaign(
                db.clone(),
                to_timestamp,
                updatable_campaign,
                updatable_pool,
                blocks_subgraph_client.clone(),
                amm_subgraph_clients.clone(),
            )
            .in_current_span()
            .map_err(move |err| UpdateError::UpdateCampaign(updatable_campaign_id, err)),
        );
    }

    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "An error happened while joining a campaign update task"
                );
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!(
                        error = ?err,
                        "An error happened in a campaign update task"
                    );
                }
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum UpdateCampaignError {
    #[error("Could not resolve AMM subgraph client")]
    ResolveAmmSubgraphClient(#[source] ResolveAmmSubgraphClientError),
    #[error("Could not activate campaign")]
    ActivateCampaign(#[source] ActivateCampaignError),
    #[error("Could not get positions from database")]
    GetPositions(#[source] ReadDbError),
    #[error("Could not fetch campaign rewards from the database")]
    FetchRewards(#[source] ReadDbError),
    #[error("Could not get current updated at value for campaign")]
    UndefinedUpdatedAt,
    #[error("Could not fetch campaign rewards from the database")]
    FetchUpdates(#[source] FetchPoolUpdatesInRangeError),
    #[error("Could not process position update event")]
    NewCampaignStateUpdater(#[source] NewCampaignStateUpdaterError),
    #[error("Could not process position update event")]
    ProcessUpdate(#[source] ProcessUpdateError),
    #[error("Could not get the updated campaign entities at the update range upper block")]
    FinalizeError(#[source] FinalizeError),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] WriteDbError),
}

#[tracing::instrument(skip_all, fields(to_timestamp = %to_timestamp, campaign_id = %campaign.id))]
async fn update_campaign<D: MetromDb, A: AmmSubgraphOps, B: BlocksSubgraphOps>(
    db: D,
    to_timestamp: NaiveDateTime,
    mut campaign: Campaign,
    mut pool: Pool,
    blocks_subgraph_client: Arc<B>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<(), UpdateCampaignError> {
    let amm_subgraph_client = resolve_amm_subgraph_client(&pool, amm_subgraph_clients)
        .await
        .map_err(UpdateCampaignError::ResolveAmmSubgraphClient)?;

    let (pool_updates_from_timestamp, positions) = if let None = campaign.updated_at {
        activate_campaign(
            &mut campaign,
            &mut pool,
            amm_subgraph_client.clone(),
            blocks_subgraph_client.clone(),
        )
        .await
        .map_err(UpdateCampaignError::ActivateCampaign)?
    } else {
        tracing::debug!("Getting campaign positions from database");
        let positions = db
            .get_campaign_positions(&campaign)
            .await
            .map_err(UpdateCampaignError::GetPositions)?;

        let pool_updates_from_timestamp = campaign
            .updated_at
            .ok_or(UpdateCampaignError::UndefinedUpdatedAt)?;

        (pool_updates_from_timestamp, positions)
    };

    tracing::debug!(
        positions_amount = positions.len(),
        "Campaign positions fetched"
    );

    let rewards = db
        .get_campaign_rewards(&campaign)
        .await
        .map_err(UpdateCampaignError::FetchRewards)?;
    tracing::debug!(rewards_amount = rewards.len(), "Campaign rewards fetched");

    let update_to = to_timestamp.min(campaign.to);

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(pool.address, pool_updates_from_timestamp, update_to)
        .await
        .map_err(UpdateCampaignError::FetchUpdates)?;
    tracing::debug!(from = %pool_updates_from_timestamp, to = %update_to, updates_amount = positions.len(), "Fetched update events in block range");

    let mut updater = CampaignStateUpdater::new(campaign, pool, rewards, positions)
        .map_err(UpdateCampaignError::NewCampaignStateUpdater)?;

    for update in updates.into_iter() {
        updater
            .process_update(update)
            .map_err(UpdateCampaignError::ProcessUpdate)?;
    }

    let ((updated_campaign, updated_pool), updated_rewards, updated_positions, reward_assignments) =
        updater
            .finalize(update_to)
            .map_err(UpdateCampaignError::FinalizeError)?;

    db.update_campaign(
        &updated_campaign,
        &updated_pool,
        &updated_rewards,
        &updated_positions,
        &reward_assignments,
    )
    .await
    .map_err(UpdateCampaignError::UpdateDatabase)
}

#[derive(Error, Debug)]
pub enum ActivateCampaignError {
    #[error("Could not fetch campaign's activation block")]
    FetchActivationBlock(#[source] FetchBlockAtError),
    #[error("Could not fetch campaign pool's tick at activation block")]
    FetchPoolTick(#[source] FetchPoolTickAtBlockError),
    #[error("Could not fetch campaign positions at activation block")]
    FetchPositions(#[source] FetchInitialCampaignPositionsAtBlockError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id))]
async fn activate_campaign<A: AmmSubgraphOps, B: BlocksSubgraphOps>(
    campaign: &mut Campaign,
    pool: &mut Pool,
    amm_subgraph_client: Arc<A>,
    blocks_subgraph_client: Arc<B>,
) -> Result<(NaiveDateTime, Vec<Position>), ActivateCampaignError> {
    tracing::info!("Activating campaign");

    let campaign_activation_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .await
        .map_err(ActivateCampaignError::FetchActivationBlock)?;

    let pool_tick = amm_subgraph_client
        .fetch_pool_tick_at_block(&pool.address, &campaign_activation_block.number)
        .await
        .map_err(ActivateCampaignError::FetchPoolTick)?;
    tracing::debug!(
        activation_block_number = %campaign_activation_block.number,
        pool_tick = %pool_tick,
        "Fetched pool tick at campaign's activation block",
    );

    let positions = amm_subgraph_client
        .fetch_initial_campaign_positions_at_block(
            &campaign,
            &pool,
            &campaign_activation_block.number,
        )
        .await
        .map_err(ActivateCampaignError::FetchPositions)?;
    tracing::debug!(
        positions_amount = positions.len(),
        "Fetched non-zero liquidity positions",
    );

    campaign.updated_at = Some(campaign.from.clone());
    pool.tick = Some(pool_tick);
    pool.amm = Some(amm_subgraph_client.amm());

    Ok((campaign_activation_block.timestamp, positions))
}
