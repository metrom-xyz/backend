use std::sync::Arc;

use diesel_async::pooled_connection::deadpool::PoolError;
use futures::StreamExt;
use thiserror::Error;

use crate::{
    db::{MetromDb, ReadDbError, WriteDbError},
    subgraph::{
        FetchFactoryDeploymentBlockError, MetromSubgraphClient,
        StreamNewCampaingsInBlocksRangeError,
    },
    types::BigUint,
};

#[derive(Error, Debug)]
pub enum IndexError {
    #[error("Could not get database connection from pool")]
    DbConnection(#[source] PoolError),
    #[error("Could not resolve from block")]
    ResolveFromBlock(#[source] ResolveFromBlockError),
    #[error("Could not get new campaigns from block {0} to {1}")]
    StreamNewCampaignsInBlocksRange(
        BigUint,
        BigUint,
        #[source] StreamNewCampaingsInBlocksRangeError,
    ),
    #[error("Could not advance indexing state in the database")]
    Advance(#[source] WriteDbError),
}

#[tracing::instrument(skip_all, fields(to_block = %to_block))]
pub async fn index<D: MetromDb>(
    db: D,
    chain_id: BigUint,
    to_block: BigUint,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> Result<(), IndexError> {
    tracing::debug!("Resolving from block");
    let from_block = resolve_from_block(db.clone(), &chain_id, &metrom_subgraph_client)
        .await
        .map_err(IndexError::ResolveFromBlock)?;
    tracing::debug!("Resolved latest checkpoint block: {}", from_block);

    let mut new_campaigns = vec![];
    let mut new_rewards = vec![];

    {
        tracing::debug!(
            from_block = %from_block,
            to_block = %to_block,
            "Streaming new campaigns in block range",
        );
        let mut stream =
            metrom_subgraph_client.stream_new_campaigns_in_blocks_range(&from_block, &to_block);

        while let Some(campaign) = stream.next().await {
            let campaign_with_rewards = campaign.map_err(|err| {
                IndexError::StreamNewCampaignsInBlocksRange(
                    from_block.clone(),
                    to_block.clone(),
                    err,
                )
            })?;
            tracing::debug!(
                address = %campaign_with_rewards.0.address,
                "New campaign detected",
            );
            new_campaigns.push(campaign_with_rewards.0);
            new_rewards.extend(campaign_with_rewards.1.into_iter());
        }
    }

    db.advance_indexing(&chain_id, &to_block, &new_campaigns, &new_rewards)
        .await
        .map_err(IndexError::Advance)
}

#[derive(Error, Debug)]
pub enum ResolveFromBlockError {
    #[error("Could not get chain checkpoint from the database")]
    GetCheckpoint(#[source] ReadDbError),
    #[error("Could not fetch factory deployment block")]
    FetchFactoryDeploymentBlock(#[source] FetchFactoryDeploymentBlockError),
}

pub async fn resolve_from_block<D: MetromDb>(
    db: D,
    chain_id: &BigUint,
    metrom_subgraph_client: &MetromSubgraphClient,
) -> Result<BigUint, ResolveFromBlockError> {
    let checkpoint = db
        .get_chain_checkpoint(chain_id)
        .await
        .map_err(ResolveFromBlockError::GetCheckpoint)?;

    let from_block = if let Some(checkpoint) = checkpoint.as_ref() {
        tracing::debug!("Checkpoint entity found in the database, taking its block number");
        checkpoint.block_number.clone()
    } else {
        tracing::debug!("No checkpoint entity found in the database, fetching factory's deployment block in target chain");
        metrom_subgraph_client
            .fetch_factory_deployment_block()
            .await
            .map_err(ResolveFromBlockError::FetchFactoryDeploymentBlock)?
            .number
    };

    Ok(from_block)
}
