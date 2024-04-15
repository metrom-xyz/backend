mod position;
mod tick;
mod utils;

use std::{collections::HashMap, sync::Arc};

use futures::TryFutureExt;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use self::{
    position::{process_position_update, update_position_weights, ProcessPositionUpdateError},
    tick::{process_tick_update, ProcessTickUpdateError},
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
    types::{
        Address, BigUint, BlockNumberAndTime, Campaign, PoolUpdate, Position,
        UpdatePositionWeightError,
    },
};

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("Could not get updatable campaigns")]
    GetUpdatableCampaigns(#[source] ReadDbError),
    #[error("Error while updating campaign {0}")]
    UpdateCampaign(Address, #[source] UpdateCampaignError),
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
    tracing::debug!("Getting updatable campaigns from the database");
    let updatable_campaigns = db
        .get_updatable_campaigns(&chain_id, &to_block)
        .await
        .map_err(UpdateError::GetUpdatableCampaigns)?;

    if updatable_campaigns.len() > 0 {
        tracing::info!(
            "{} campaign(s) are in an updatable state",
            updatable_campaigns.len()
        );
    } else {
        tracing::debug!("No updatable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for updatable_campaign in updatable_campaigns.into_iter() {
        let updatable_campaign_address = updatable_campaign.address;
        tracing::debug!(campaign_address = %updatable_campaign_address, "Updating campaign");
        join_set.spawn(
            update_campaign(
                db.clone(),
                to_block.clone(),
                updatable_campaign,
                blocks_subgraph_client.clone(),
                amm_subgraph_clients.clone(),
            )
            .in_current_span()
            .map_err(move |err| UpdateError::UpdateCampaign(updatable_campaign_address, err)),
        );
    }

    tracing::debug!("Waiting for update tasks to finish");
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
                } else {
                    tracing::debug!("Activation/update task finished");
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
    PositionUpdate(#[source] ProcessPositionUpdateError),
    #[error("Could not process tick update event")]
    TickUpdate(#[source] ProcessTickUpdateError),
    #[error("Could not process the campaign positions final update")]
    FinalUpdate(#[source] UpdatePositionWeightError),
    #[error("Could not update the campaign in the database")]
    Update(#[source] WriteDbError),
}

#[tracing::instrument(skip_all, fields(to_block = %to_block.number, campaign_address = %campaign.address))]
async fn update_campaign<D: MetromDb, A: AmmSubgraphOps, B: BlocksSubgraphOps>(
    db: D,
    to_block: BlockNumberAndTime,
    mut campaign: Campaign,
    blocks_subgraph_client: Arc<B>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<(), UpdateCampaignError> {
    tracing::debug!("Resolving update range");
    let (from_block, to_block) =
        resolve_update_range(&campaign, to_block, blocks_subgraph_client.clone())
            .await
            .map_err(UpdateCampaignError::ResolveUpdateRange)?;
    tracing::debug!(from_block = %from_block.number, to_block = %to_block.number, "Resolved update block range");

    let amm_subgraph_client = resolve_amm_subgraph_client(&campaign, amm_subgraph_clients)
        .await
        .map_err(UpdateCampaignError::ResolveAmmSubgraphClient)?;

    let positions = if let None = campaign.update_block_number {
        tracing::debug!("Activating campaign");

        tracing::debug!(
            from_block = %from_block.number,
            "Fetching pool tick at from block"
        );
        let pool_tick = amm_subgraph_client
            .fetch_pool_tick_at_block(&campaign.pool_address, &from_block.number)
            .await
            .map_err(UpdateCampaignError::FetchPoolTick)?;
        tracing::debug!(
            from_block_number = %from_block.number,
            pool_tick = %pool_tick,
            "Fetched pool tick at from block",
        );

        tracing::debug!(
            from_block_number = %from_block.number,
            "Fetching campaign non zero liquidity positions at from block",
        );
        let positions = amm_subgraph_client
            .fetch_initial_campaign_positions_at_block(&campaign, &from_block.number)
            .await
            .map_err(UpdateCampaignError::FetchPoolNonZeroLiquidityPositionsAtBlock)?;
        tracing::debug!(
            amount = positions.len(),
            "Initial campaign positions successfully fetched",
        );

        // updating initial campaign data since we're activating it
        campaign.update_block_number = Some(from_block.number.clone());
        campaign.update_block_timestamp = Some(from_block.time.clone());
        campaign.pool_tick = Some(pool_tick);
        campaign.amm = Some(amm_subgraph_client.amm());

        positions
    } else {
        tracing::debug!("Getting campaign positions from database");
        db.get_campaign_positions(&campaign)
            .await
            .map_err(UpdateCampaignError::GetCampaignPositions)?
    };

    tracing::debug!(amount = positions.len(), "Position(s) fetched");

    let updated_positions = fetch_and_process_updates(
        &mut campaign,
        positions,
        &from_block,
        &to_block,
        amm_subgraph_client,
    )
    .await?;

    db.update_campaign(&to_block, &campaign, &updated_positions)
        .await
        .map_err(UpdateCampaignError::Update)
}

#[tracing::instrument(skip_all, fields(to_block = %to_block.number, campaign_address = %campaign.address))]
pub async fn fetch_and_process_updates<A: AmmSubgraphOps>(
    campaign: &mut Campaign,
    positions: Vec<Position>,
    from_block: &BlockNumberAndTime,
    to_block: &BlockNumberAndTime,
    amm_subgraph_client: Arc<A>,
) -> Result<Vec<Position>, UpdateCampaignError> {
    let mut positions_by_subgraph_id =
        positions
            .into_iter()
            .fold(HashMap::new(), |mut map, position| {
                map.insert(position.subgraph_id.clone(), position);
                map
            });

    tracing::debug!(
        from_block = %from_block.number,
        to_block = %to_block.number,
        "Fetching update events in update block range",
    );
    let updates = amm_subgraph_client
        .fetch_pool_updates_in_blocks_range(
            campaign.pool_address,
            from_block.number.clone(),
            to_block.number.clone(),
        )
        .await
        .map_err(UpdateCampaignError::FetchPoolUpdatesInBlocksRange)?;
    for update in updates.into_iter() {
        match update {
            PoolUpdate::Position(position_update) => {
                process_position_update(campaign, &mut positions_by_subgraph_id, position_update)
                    .map_err(UpdateCampaignError::PositionUpdate)?;
                tracing::debug!("New position update processed");
            }
            PoolUpdate::Tick(tick_update) => {
                process_tick_update(campaign, &mut positions_by_subgraph_id, tick_update)
                    .map_err(UpdateCampaignError::TickUpdate)?;
                tracing::debug!("New tick update processed");
            }
        }
    }

    let updated_tick = campaign
        .pool_tick
        .as_ref()
        .ok_or(UpdateCampaignError::NoPoolTick)?;

    let partially_updated_positions = positions_by_subgraph_id
        .into_values()
        .collect::<Vec<Position>>();

    tracing::debug!(block = %to_block.number, "Updating all eligible positions up to to block number");
    update_position_weights(updated_tick, partially_updated_positions, &to_block.number)
        .map_err(UpdateCampaignError::FinalUpdate)
}
