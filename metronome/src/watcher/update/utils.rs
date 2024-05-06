use std::sync::Arc;

use chrono::Utc;
use futures::TryFutureExt;
use metrom_commons::{Address, BigUint, Campaign};
use thiserror::Error;
use tokio::task::{JoinError, JoinSet};

use crate::{
    subgraph::{AmmSubgraphOps, BlocksSubgraphOps, FetchBlockAtError},
    types::BlockNumberAndTime,
};

#[derive(Error, Debug)]
pub enum ResolveUpdateRangeError {
    #[error("Could not resolve update range from block")]
    From(#[source] ResolveUpdateRangeFromBlockError),
    #[error("Could not resolve update range to block")]
    To(#[source] ResolveUpdateRangeToBlockError),
}

pub async fn resolve_update_range<B: BlocksSubgraphOps>(
    campaign: &Campaign,
    unresolved_to_block: BlockNumberAndTime,
    blocks_subgraph_client: Arc<B>,
) -> Result<(BlockNumberAndTime, BlockNumberAndTime), ResolveUpdateRangeError> {
    tokio::try_join!(
        resolve_update_range_from_block(campaign, blocks_subgraph_client.clone())
            .map_err(ResolveUpdateRangeError::From),
        resolve_update_range_to_block(unresolved_to_block, campaign, blocks_subgraph_client)
            .map_err(ResolveUpdateRangeError::To)
    )
}

#[derive(Error, Debug)]
pub enum ResolveUpdateRangeFromBlockError {
    #[error("Could not fetch block at campaign from timestamp")]
    FetchBlockAt(#[source] FetchBlockAtError),
    #[error("No update block number on campaign entity")]
    NoUpdateBlockNumber,
    #[error("No update block timeestamp on campaign entity")]
    NoUpdateBlockTimestamp,
}

async fn resolve_update_range_from_block<B: BlocksSubgraphOps>(
    campaign: &Campaign,
    blocks_subgraph_client: Arc<B>,
) -> Result<BlockNumberAndTime, ResolveUpdateRangeFromBlockError> {
    if let None = campaign.update_block_number {
        blocks_subgraph_client
            .fetch_block_at(campaign.from, None)
            .await
            .map_err(ResolveUpdateRangeFromBlockError::FetchBlockAt)
    } else {
        let from_block_number = campaign
            .update_block_number
            .as_ref()
            .ok_or(ResolveUpdateRangeFromBlockError::NoUpdateBlockNumber)?
            .clone();

        let from_block_timestamp = campaign
            .update_block_timestamp
            .as_ref()
            .ok_or(ResolveUpdateRangeFromBlockError::NoUpdateBlockTimestamp)?
            .clone();

        Ok(BlockNumberAndTime {
            number: from_block_number,
            time: from_block_timestamp,
        })
    }
}

#[derive(Error, Debug)]
pub enum ResolveUpdateRangeToBlockError {
    #[error("Could not fetch block at campaign to timestamp")]
    FetchBlockAt(#[source] FetchBlockAtError),
}

async fn resolve_update_range_to_block<B: BlocksSubgraphOps>(
    unresolved_to_block: BlockNumberAndTime,
    campaign: &Campaign,
    blocks_subgraph_client: Arc<B>,
) -> Result<BlockNumberAndTime, ResolveUpdateRangeToBlockError> {
    if Utc::now()
        .naive_utc()
        .signed_duration_since(campaign.to)
        .num_seconds()
        >= 0
    {
        // since the query to fetch pool updates in a range is exclusive
        // on the upper bound, when the campaign is finished we want to also
        // fetch the events that happened in the last block, so we send an
        // offset of 1
        blocks_subgraph_client
            .fetch_block_at(campaign.to, Some(1))
            .await
            .map_err(ResolveUpdateRangeToBlockError::FetchBlockAt)
    } else {
        Ok(unresolved_to_block)
    }
}

#[derive(Error, Debug)]
pub enum ResolveAmmSubgraphClientError {
    #[error("No subgraph client available for target chain with id {0}")]
    InvalidTargetChain(BigUint),
    #[error("No subgraph client available for resolved AMM {0}")]
    Invalid(String),
    #[error("No subgraph client available for pool 0x{0}")]
    Resolve(Address),
    #[error("Error while checking AMM ownership of pool {0}")]
    FetchOwnsPool(Address, #[source] JoinError),
}

#[tracing::instrument(skip_all)]
pub async fn resolve_amm_subgraph_client<A: AmmSubgraphOps>(
    campaign: &Campaign,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<Arc<A>, ResolveAmmSubgraphClientError> {
    if let Some(amm) = &campaign.amm {
        Ok(amm_subgraph_clients
            .iter()
            .find(|client| client.chain_id() == campaign.target_chain_id && client.amm() == *amm)
            .ok_or(ResolveAmmSubgraphClientError::Invalid(amm.clone()))?
            .clone())
    } else {
        let mut join_set = JoinSet::new();
        for subgraph_client in amm_subgraph_clients.iter() {
            if subgraph_client.chain_id() != campaign.target_chain_id {
                continue;
            }
            let subgraph_client = subgraph_client.clone();
            let pool_address = campaign.pool_address;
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
            let res = join_result.map_err(|err| {
                ResolveAmmSubgraphClientError::FetchOwnsPool(campaign.pool_address, err)
            })?;

            if let Some(res) = res {
                return Ok(res);
            }
        }

        Err(ResolveAmmSubgraphClientError::Resolve(
            campaign.pool_address,
        ))
    }
}
