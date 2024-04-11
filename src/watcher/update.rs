use std::{collections::HashMap, sync::Arc};

use chrono::{NaiveDateTime, Utc};
use futures::{StreamExt, TryFutureExt};
use num_traits::{CheckedSub, Signed};
use thiserror::Error;
use tokio::task::{JoinError, JoinSet};
use tracing_futures::Instrument;

use crate::{
    db::{MetromDb, ReadDbError, WriteDbError},
    subgraph::{
        AmmSubgraphClient, BlocksSubgraphClient, FetchBlockAtError, FetchPoolTickAtBlockError,
        StreamInitialCampaignPositionsAtBlockError, StreamPoolUpdatesInBlocksRangeError,
    },
    types::{
        Address, BigInt, BigUint, BlockNumberAndTime, Campaign, PoolUpdate, Position,
        PositionUpdate, TickUpdate,
    },
};

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("Could not get updatable campaigns")]
    GetUpdatableCampaigns(#[source] ReadDbError),
    #[error("Error while activating campaign {0}")]
    ActivateCampaign(Address, #[source] ActivateCampaignError),
    #[error("Error while updating campaign {0}")]
    UpdateCampaign(Address, #[source] UpdateCampaignError),
}

#[tracing::instrument(
    skip_all,
    fields(to_block = %to_block.number)
)]
pub async fn update<D: MetromDb>(
    db: D,
    chain_id: BigUint,
    to_block: BlockNumberAndTime,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amm_subgraph_clients: Arc<Vec<Arc<AmmSubgraphClient>>>,
) -> Result<(), UpdateError> {
    tracing::debug!("Getting updatable campaigns from the database");
    let updatable_campaigns = db
        .get_updatable_campaigns(&chain_id, &to_block.number, &to_block.time)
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

    let to_block = Arc::new(to_block);
    let mut join_set = JoinSet::new();
    for updatable_campaign in updatable_campaigns.into_iter() {
        let updatable_campaign_address = updatable_campaign.address;
        if let None = updatable_campaign.update_block {
            tracing::debug!(campaign_address = %updatable_campaign_address, "Activating campaign");
            join_set.spawn(
                activate_campaign(
                    db.clone(),
                    updatable_campaign,
                    blocks_subgraph_client.clone(),
                    amm_subgraph_clients.clone(),
                )
                .in_current_span()
                .map_err(move |err| UpdateError::ActivateCampaign(updatable_campaign_address, err)),
            );
        } else {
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

fn is_position_in_range(
    pool_tick: &BigInt,
    position_lower_tick: &BigInt,
    position_upper_tick: &BigInt,
) -> bool {
    return position_lower_tick.le(pool_tick) && position_upper_tick.ge(pool_tick);
}

#[derive(Error, Debug)]
pub enum ActivateCampaignError {
    #[error("Could not resolve AMM")]
    ResolveAmm(#[source] ResolveAmmError),
    #[error("Could not fetch from block at timestamp {0:?}")]
    FetchFromBlock(NaiveDateTime, #[source] FetchBlockAtError),
    #[error("Could not stream non zero positions")]
    StreamPoolNonZeroLiquidityPositionsAtBlock(
        #[source] StreamInitialCampaignPositionsAtBlockError,
    ),
    #[error("Could not fetch tick at block")]
    FetchPoolTickAtBlock(#[source] FetchPoolTickAtBlockError),
    #[error("Could not activate campaign in the database")]
    Activate(#[source] WriteDbError),
}

#[tracing::instrument(
    skip_all,
    fields(campaign_address = %campaign.address)
)]
async fn activate_campaign<D: MetromDb>(
    db: D,
    campaign: Campaign,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amm_subgraph_clients: Arc<Vec<Arc<AmmSubgraphClient>>>,
) -> Result<(), ActivateCampaignError> {
    tracing::debug!("Resolving campaign's targeted AMM");
    let amm_subgraph_client = resolve_amm(&campaign, amm_subgraph_clients.clone())
        .in_current_span()
        .await
        .map_err(|err| ActivateCampaignError::ResolveAmm(err))?;
    tracing::debug!(
        "Resolved campaign's targeted AMM: {}",
        amm_subgraph_client.amm
    );

    tracing::debug!(
        from_timestamp = campaign.from.and_utc().timestamp(),
        "Resolving block number at campaign from timestamp"
    );
    let from_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .await
        .map_err(|err| ActivateCampaignError::FetchFromBlock(campaign.from, err))?;
    tracing::debug!(
        from_timestamp = campaign.from.and_utc().timestamp(),
        from_block = %from_block.number,
        "Resolved block number at campaign from timestamp"
    );

    tracing::debug!(
        from_block = %from_block.number,
        "Fetching pool tick at from block"
    );
    let pool_tick = amm_subgraph_client
        .fetch_pool_tick_at_block(&campaign.pool_address, &from_block.number)
        .await
        .map_err(ActivateCampaignError::FetchPoolTickAtBlock)?;
    tracing::debug!(
        from_block_number = %from_block.number,
        pool_tick = %pool_tick,
        "Resolved pool tick at from block",
    );

    let mut positions = vec![];
    {
        tracing::debug!(
            from_block_number = %from_block.number,
            "Streaming campaign non zero liquidity positions at from block",
        );
        let mut stream = amm_subgraph_client
            .stream_initial_campaign_positions_at_block(&campaign, &from_block.number);

        while let Some(position) = stream.next().await {
            let position = position
                .map_err(ActivateCampaignError::StreamPoolNonZeroLiquidityPositionsAtBlock)?;
            tracing::debug!(
                owner = %position.owner,
                lower_tick = %position.lower_tick,
                upper_tick = %position.upper_tick,
                direct = %position.direct,
                liquidity = %position.liquidity,
                "New position successfully fetched",
            );
            positions.push(position)
        }
    }

    db.activate_campaign(
        &campaign,
        &from_block.number,
        &positions,
        &pool_tick,
        &amm_subgraph_client.amm,
    )
    .await
    .map_err(ActivateCampaignError::Activate)
}

#[derive(Error, Debug)]
pub enum ResolveAmmError {
    #[error("No subgraph client available for pool 0x{0}")]
    InvalidAmm(Address),
    #[error("Error while checking AMM ownership of pool {0}")]
    FetchOwnsPool(Address, #[source] JoinError),
}

#[tracing::instrument(skip_all)]
async fn resolve_amm(
    campaign: &Campaign,
    amm_subgraph_clients: Arc<Vec<Arc<AmmSubgraphClient>>>,
) -> Result<Arc<AmmSubgraphClient>, ResolveAmmError> {
    let mut join_set = JoinSet::new();
    for subgraph_client in amm_subgraph_clients.iter() {
        let subgraph_client = subgraph_client.clone();
        let pool_address = campaign.pool_address;
        tracing::debug!(
            amm = subgraph_client.amm,
            pool = %pool_address,
            "Checking ownership of pool from AMM"
        );
        join_set.spawn(async move {
            if let Ok(owned) = subgraph_client.fetch_owns_pool(&pool_address).await {
                if owned {
                    Some(subgraph_client)
                } else {
                    None
                }
            } else {
                None
            }
        });
    }

    while let Some(join_result) = join_set.join_next().await {
        let res = join_result
            .map_err(|err| ResolveAmmError::FetchOwnsPool(campaign.pool_address, err))?;

        if let Some(res) = res {
            return Ok(res);
        }
    }

    Err(ResolveAmmError::InvalidAmm(campaign.pool_address))
}

#[derive(Error, Debug)]
pub enum UpdateCampaignError {
    #[error("No resolved AMM for supposedly active campaign")]
    NoAmm,
    #[error("No AMM subgraph client available for AMM {0}")]
    NoAmmSubgraphClient(String),
    #[error("No update block for supposedly active campaign")]
    NoUpdateBlock,
    #[error("Could not fetch block at campaign to timestamp {0}")]
    FetchBlockAt(NaiveDateTime, #[source] FetchBlockAtError),
    #[error("Could not get positions for campaign")]
    GetCampaignPositions(#[source] ReadDbError),
    #[error("Could not get update events")]
    StreamPoolUpdatesInBlocksRange(#[source] StreamPoolUpdatesInBlocksRangeError),
    #[error("Could not process position update event")]
    PositionUpdate(#[source] UpdatePositionError),
    #[error("Could not process tick update event")]
    TickUpdate(#[source] UpdateTickError),
    #[error("Could not process tick update event")]
    End(#[source] FinalizeCampaignError),
    #[error("Could not update the campaign in the database")]
    Update(#[source] WriteDbError),
}

#[tracing::instrument(skip_all, fields(to_block = %to_block.number, campaign_address = %campaign.address))]
async fn update_campaign<D: MetromDb>(
    db: D,
    to_block: Arc<BlockNumberAndTime>,
    mut campaign: Campaign,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amm_subgraph_clients: Arc<Vec<Arc<AmmSubgraphClient>>>,
) -> Result<(), UpdateCampaignError> {
    tracing::debug!("Resolving campaign AMM");
    let amm = campaign.amm.as_ref().ok_or(UpdateCampaignError::NoAmm)?;
    tracing::debug!(amm, "Resolved campaign AMM");

    tracing::debug!("Resolving AMM subgraph client");
    let amm_subgraph_client = amm_subgraph_clients
        .iter()
        .find(|client| client.amm == *amm)
        .ok_or(UpdateCampaignError::NoAmmSubgraphClient(amm.clone()))?;

    tracing::debug!("Resolving update range from block number");
    let from_block_number = campaign
        .update_block
        .as_ref()
        .ok_or(UpdateCampaignError::NoUpdateBlock)?;
    tracing::debug!(
        from_block = %from_block_number,
        "Resolved update range from block number"
    );

    tracing::debug!("Resolving update range to block number");
    let (to_block_number, ended) = if Utc::now()
        .naive_utc()
        .signed_duration_since(campaign.to)
        .num_seconds()
        > 0
    {
        tracing::debug!("Campaign has ended, fetching to block number at campaign to timestamp");
        let block_number = blocks_subgraph_client
            .fetch_block_at(campaign.to)
            .await
            .map_err(|err| UpdateCampaignError::FetchBlockAt(campaign.to, err))?
            .number;
        (block_number, true)
    } else {
        tracing::debug!("Using latest block number");
        (to_block.number.clone(), false)
    };
    tracing::debug!(to_block = %to_block_number, "Resolved range to block number");

    tracing::debug!("Getting campaign's positions from database");
    let mut positions_by_subgraph_id = db
        .get_campaign_positions(&campaign)
        .await
        .map_err(UpdateCampaignError::GetCampaignPositions)?
        .into_iter()
        .fold(HashMap::new(), |mut map, position| {
            map.insert(position.subgraph_id.clone(), position);
            map
        });
    tracing::debug!(
        amount = positions_by_subgraph_id.len(),
        "Position(s) fetched"
    );

    tracing::debug!(
        from_block = %from_block_number,
        to_block = %to_block_number,
        "Streaming update events in update blocks range",
    );
    let mut stream = amm_subgraph_client.stream_pool_updates_in_blocks_range(
        campaign.pool_address,
        from_block_number.clone(),
        to_block_number.clone(),
    );
    while let Some(update) = stream.next().await {
        let update =
            update.map_err(|err| UpdateCampaignError::StreamPoolUpdatesInBlocksRange(err))?;

        match update {
            PoolUpdate::Position(position_update) => {
                update_position(&campaign, &mut positions_by_subgraph_id, position_update)
                    .map_err(UpdateCampaignError::PositionUpdate)?;
                tracing::debug!("New position update processed");
            }
            PoolUpdate::Tick(tick_update) => {
                update_tick(&mut campaign, &mut positions_by_subgraph_id, tick_update)
                    .map_err(UpdateCampaignError::TickUpdate)?;
                tracing::debug!("New tick update processed");
            }
        }
    }

    if ended {
        tracing::debug!(block = %to_block_number, "Finalizing campaign as the end block was reached");
        finalize_campaign(&campaign, &mut positions_by_subgraph_id, &to_block_number)
            .map_err(UpdateCampaignError::End)?;
    }

    db.update_campaign(
        &campaign,
        &to_block_number,
        &positions_by_subgraph_id
            .into_values()
            .collect::<Vec<Position>>(),
    )
    .await
    .map_err(UpdateCampaignError::Update)
}

#[derive(Error, Debug)]
pub enum UpdatePositionError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
    #[error("Invalid delta {0}")]
    InvalidDelta(BigInt),
    #[error("Negative update block range")]
    NegativeUpdateBlocksRange,
    #[error("Tried to burn from non existing position")]
    NegativeBurn,
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
}

#[tracing::instrument(skip_all, fields(campaign_address = %campaign.address, update_block = %update.block_number))]
fn update_position(
    campaign: &Campaign,
    positions_by_subgraph_id: &mut HashMap<Vec<u8>, Position>,
    update: PositionUpdate,
) -> Result<(), UpdatePositionError> {
    let pool_tick = campaign
        .pool_tick
        .as_ref()
        .ok_or(UpdatePositionError::NoPoolTick)?;

    if let Some(updated_position) = positions_by_subgraph_id.get_mut(&update.subgraph_id) {
        tracing::debug!("Updating previously registered position");

        let delta_uint = BigUint(
            update
                .delta
                .abs()
                .to_biguint()
                .ok_or(UpdatePositionError::InvalidDelta(update.delta.clone()))?,
        );
        if update.delta.is_negative() {
            updated_position.liquidity = BigUint(
                updated_position
                    .liquidity
                    .checked_sub(&delta_uint)
                    .ok_or(UpdatePositionError::BurnMoreThanAllowed)?,
            );
        } else {
            updated_position.liquidity += delta_uint;
        }

        if is_position_in_range(
            pool_tick,
            &updated_position.lower_tick,
            &updated_position.upper_tick,
        ) {
            tracing::debug!("Updating position weight as it currently is in range");
            let blocks_since_last_update = update
                .block_number
                .checked_sub(&updated_position.update_block)
                .ok_or(UpdatePositionError::NegativeUpdateBlocksRange)?;
            updated_position.weight +=
                updated_position.liquidity.clone() * BigUint(blocks_since_last_update);
        }

        updated_position.update_block = update.block_number;
    } else {
        let resolved_delta = update
            .delta
            .to_biguint()
            .ok_or(UpdatePositionError::NegativeBurn)?;

        tracing::debug!("Adding new position");
        positions_by_subgraph_id.insert(
            update.subgraph_id.clone(),
            Position {
                chain_id: campaign.chain_id.clone(),
                campaign_address: campaign.address,
                subgraph_id: update.subgraph_id,
                owner: update.owner,
                lower_tick: update.lower_tick,
                upper_tick: update.upper_tick,
                liquidity: resolved_delta,
                direct: update.direct,
                weight: BigUint::zero(),
                update_block: update.block_number,
            },
        );
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum UpdateTickError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
    #[error("Negative update block range")]
    NegativeUpdateBlocksRange,
}

#[tracing::instrument(skip_all, fields(campaign_address = %campaign.address, update_block = %update.block_number))]
fn update_tick(
    campaign: &mut Campaign,
    positions: &mut HashMap<Vec<u8>, Position>,
    update: TickUpdate,
) -> Result<(), UpdateTickError> {
    let pool_tick = campaign
        .pool_tick
        .as_ref()
        .ok_or(UpdateTickError::NoPoolTick)?;

    tracing::debug!(new_tick = %update.new_tick, "Updating positions");
    for position in positions.values_mut() {
        let currently_active =
            is_position_in_range(&pool_tick, &position.lower_tick, &position.upper_tick);

        if currently_active {
            let blocks_since_last_update = update
                .block_number
                .checked_sub(&position.update_block)
                .ok_or(UpdateTickError::NegativeUpdateBlocksRange)?;
            position.weight += position.liquidity.clone() * BigUint(blocks_since_last_update);
        }

        position.update_block = update.block_number.clone();
    }

    tracing::debug!(new_tick = %update.new_tick, "Updating campaign's pool tick");
    campaign.pool_tick = Some(update.new_tick);

    Ok(())
}

#[derive(Error, Debug)]
pub enum FinalizeCampaignError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
    #[error("Negative update block range")]
    NegativeUpdateBlocksRange,
}

#[tracing::instrument(skip_all, fields(end_block = %end_block))]
fn finalize_campaign(
    campaign: &Campaign,
    positions: &mut HashMap<Vec<u8>, Position>,
    end_block: &BigUint,
) -> Result<(), FinalizeCampaignError> {
    let pool_tick = campaign
        .pool_tick
        .as_ref()
        .ok_or(FinalizeCampaignError::NoPoolTick)?;

    tracing::debug!(
        amount = positions.len(),
        "Updating campaign positions to final state as the campaign ended"
    );
    for position in positions.values_mut() {
        if is_position_in_range(pool_tick, &position.lower_tick, &position.upper_tick) {
            let blocks_since_last_update = end_block
                .checked_sub(&position.update_block)
                .ok_or(FinalizeCampaignError::NegativeUpdateBlocksRange)?;
            position.weight += position.liquidity.clone() * BigUint(blocks_since_last_update);
        }
        position.update_block = end_block.clone();
    }

    Ok(())
}
