mod updater;
mod utils;

#[cfg(feature = "cli")]
pub use position::update_position_weights;

use std::sync::Arc;

use futures::TryFutureExt;
use metrom_commons::{BigUint, Bytes32, Campaign, Pool};
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use self::{
    updater::{
        CampaignStateUpdater, GetUpdatedEntitiesAtBlock, NewCampaignStateUpdaterError,
        ProcessUpdateError,
    },
    utils::{
        resolve_amm_subgraph_client, resolve_update_range, ResolveAmmSubgraphClientError,
        ResolveUpdateRangeError,
    },
};
use crate::{
    db::{MetromDb, ReadDbError, WriteDbError},
    subgraph::{
        AmmSubgraphOps, BlocksSubgraphOps, FetchInitialCampaignPositionsAtBlockError,
        FetchPoolTickAtBlockError, FetchPoolUpdatesInBlocksRangeError,
    },
    types::BlockNumberAndTime,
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
    fields(to_block = %to_block.number)
)]
pub async fn update<D: MetromDb, A: AmmSubgraphOps, B: BlocksSubgraphOps>(
    db: D,
    chain_id: BigUint,
    to_block: BlockNumberAndTime,
    blocks_subgraph_client: Arc<B>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<(), UpdateError> {
    tracing::info!("Running updater");

    let updatable_campaign_and_pools = db
        .get_updatable_campaign_and_pools(&chain_id, &to_block)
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
                to_block.clone(),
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
                    "An error happened while joining a campaign activation/update task"
                );
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!(
                        error = ?err,
                        "An error happened in a campaign activation/update task"
                    );
                }
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum UpdateCampaignError {
    #[error("Could not resolve update range")]
    ResolveUpdateRange(#[source] ResolveUpdateRangeError),
    #[error("Could not resolve AMM subgraph client")]
    ResolveAmmSubgraphClient(#[source] ResolveAmmSubgraphClientError),
    #[error("Could not fetch campaign rewards from the database")]
    FetchRewards(#[source] ReadDbError),
    #[error("Could not fetch pool tick while activating campaign")]
    FetchPoolTick(#[source] FetchPoolTickAtBlockError),
    #[error(
        "Could not fetch pool non zero liquidity positions at block while activating campaign"
    )]
    FetchPoolNonZeroLiquidityPositionsAtBlock(#[source] FetchInitialCampaignPositionsAtBlockError),
    #[error("Could not get positions for campaign")]
    GetCampaignPositions(#[source] ReadDbError),
    #[error("No pool tick in the passed campaign")]
    NoPoolTick,
    #[error("Could not get update events")]
    FetchPoolUpdatesInBlocksRange(#[source] FetchPoolUpdatesInBlocksRangeError),
    #[error("Could not process position update event")]
    NewCampaignStateUpdater(#[source] NewCampaignStateUpdaterError),
    #[error("Could not process position update event")]
    ProcessUpdate(#[source] ProcessUpdateError),
    #[error("Could not get the updated campaign entities at the update range upper block")]
    GetUpdatedEntitiesAtBlock(#[source] GetUpdatedEntitiesAtBlock),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] WriteDbError),
}

#[tracing::instrument(skip_all, fields(unresolved_to_block = %unresolved_to_block.number, campaign_id = %campaign.id))]
async fn update_campaign<D: MetromDb, A: AmmSubgraphOps, B: BlocksSubgraphOps>(
    db: D,
    unresolved_to_block: BlockNumberAndTime,
    mut campaign: Campaign,
    mut pool: Pool,
    blocks_subgraph_client: Arc<B>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<(), UpdateCampaignError> {
    tracing::debug!("Resolving update range");
    let (from_block, to_block) = resolve_update_range(
        &campaign,
        unresolved_to_block,
        blocks_subgraph_client.clone(),
    )
    .await
    .map_err(UpdateCampaignError::ResolveUpdateRange)?;

    if from_block.number == to_block.number {
        tracing::info!("Resolved update block range is nil, skipping update");
        return Ok(());
    }

    tracing::debug!(from_block = %from_block.number, to_block = %to_block.number, "Resolved update block range");

    let amm_subgraph_client = resolve_amm_subgraph_client(&pool, amm_subgraph_clients)
        .await
        .map_err(UpdateCampaignError::ResolveAmmSubgraphClient)?;

    let positions = if let None = campaign.update_block_number {
        tracing::info!("Activating campaign");

        let pool_tick = amm_subgraph_client
            .fetch_pool_tick_at_block(&pool.address, &from_block.number)
            .await
            .map_err(UpdateCampaignError::FetchPoolTick)?;
        tracing::debug!(
            from_block_number = %from_block.number,
            pool_tick = %pool_tick,
            "Fetched pool tick at from block",
        );

        let positions = amm_subgraph_client
            .fetch_initial_campaign_positions_at_block(&campaign, &pool, &from_block.number)
            .await
            .map_err(UpdateCampaignError::FetchPoolNonZeroLiquidityPositionsAtBlock)?;
        tracing::debug!(
            positions_amount = positions.len(),
            "Fetched non-zero liquidity positions",
        );

        // updating initial campaign and pool data since we're activating it
        campaign.update_block_number = Some(from_block.number.clone());
        campaign.update_block_timestamp = Some(from_block.time.clone());
        pool.tick = Some(pool_tick);
        pool.amm = Some(amm_subgraph_client.amm());

        positions
    } else {
        tracing::debug!("Getting campaign positions from database");
        db.get_campaign_positions(&campaign)
            .await
            .map_err(UpdateCampaignError::GetCampaignPositions)?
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

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_blocks_range(
            pool.address,
            from_block.number.clone(),
            to_block.number.clone(),
        )
        .await
        .map_err(UpdateCampaignError::FetchPoolUpdatesInBlocksRange)?;
    tracing::debug!(
        from_block = %from_block.number,
        to_block = %to_block.number,
        updates_amount = positions.len(),
        "Fetched update events in block range"
    );

    let mut updater = CampaignStateUpdater::new(campaign, pool, rewards, positions)
        .map_err(UpdateCampaignError::NewCampaignStateUpdater)?;

    for update in updates.into_iter() {
        updater
            .process_update(update)
            .map_err(UpdateCampaignError::ProcessUpdate)?;
    }

    let (updated_campaign, updated_pool, updated_rewards, updated_positions) = updater
        .get_updated_entities_at_block(to_block.clone())
        .map_err(UpdateCampaignError::GetUpdatedEntitiesAtBlock)?;

    db.update_campaign(
        &to_block,
        &updated_campaign,
        &updated_pool,
        &updated_rewards,
        &updated_positions,
    )
    .await
    .map_err(UpdateCampaignError::UpdateDatabase)
}
