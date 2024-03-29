use std::sync::Arc;

use diesel::prelude::*;
use diesel_async::{
    pg::AsyncPgConnection,
    pooled_connection::deadpool::{Pool, PoolError},
    scoped_futures::ScopedFutureExt,
    AsyncConnection, RunQueryDsl,
};
use futures::StreamExt;
use thiserror::Error;

use crate::{
    db::{
        models::Checkpoint,
        schema::{campaigns, checkpoints, rewards},
        BigUint,
    },
    subgraph::metrom_client::{
        FetchFactoryDeploymentBlockError, MetromSubgraphClient,
        StreamNewCampaingsInBlocksRangeError,
    },
};

#[derive(Error, Debug)]
pub enum IndexError {
    #[error("Could not get database connection from pool")]
    DbConnection(#[from] PoolError),
    #[error("Could not get chain checkpoint from the database")]
    GetCheckpoint(#[from] diesel::result::Error),
    #[error("Could not fetch factory deployment block")]
    FetchFactoryDeploymentBlock(#[from] FetchFactoryDeploymentBlockError),
    #[error("Could not get new campaigns from block {0} to {1}")]
    StreamNewCampaignsInBlocksRange(
        BigUint,
        BigUint,
        #[source] StreamNewCampaingsInBlocksRangeError,
    ),
    #[error("Could not update database")]
    UpdateDbTransaction(#[source] diesel::result::Error),
}

#[tracing::instrument(skip_all, fields(to_block = %to_block))]
pub async fn index(
    db_connection_pool: Pool<AsyncPgConnection>,
    chain_id: BigUint,
    to_block: BigUint,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> Result<(), IndexError> {
    tracing::debug!("Getting database connection from pool");
    let mut db_connection = db_connection_pool
        .get()
        .await
        .map_err(|err| IndexError::DbConnection(err))?;

    tracing::debug!("Resolving from block");
    let checkpoint = checkpoints::table
        .find(&chain_id)
        .select(Checkpoint::as_select())
        .first(&mut db_connection)
        .await
        .optional()
        .map_err(|err| IndexError::GetCheckpoint(err))?;
    let from_block = if let Some(checkpoint) = checkpoint.as_ref() {
        tracing::debug!("Checkpoint entity found in the database, taking its block number");
        checkpoint.block_number.clone()
    } else {
        tracing::debug!("No checkpoint entity found in the database, fetching factory's deployment block in target chain");
        metrom_subgraph_client
            .fetch_factory_deployment_block()
            .await
            .map_err(|err| IndexError::FetchFactoryDeploymentBlock(err))?
            .number
    };
    tracing::debug!("Resolved latest checkpoint block: {}", from_block);

    let mut campaigns = vec![];
    let mut rewards = vec![];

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
            campaigns.push(campaign_with_rewards.0);
            rewards.extend(campaign_with_rewards.1.into_iter());
        }
    }

    if campaigns.is_empty() {
        tracing::info!("No new campaigns to insert into the database");
        return Ok(());
    }

    db_connection
        .transaction(|tx_connection| {
            async move {
                tracing::info!(
                    amount = campaigns.len(),
                    "Inserting new campaigns into the database"
                );
                diesel::insert_into(campaigns::table)
                    .values(&campaigns)
                    .on_conflict_do_nothing()
                    .execute(tx_connection)
                    .await?;
                diesel::insert_into(rewards::table)
                    .values(&rewards)
                    .on_conflict_do_nothing()
                    .execute(tx_connection)
                    .await?;

                tracing::debug!(block = %to_block, "Updating chain checkpoint block");
                diesel::insert_into(checkpoints::table)
                    .values((
                        checkpoints::chain_id.eq(&chain_id),
                        checkpoints::block_number.eq(&to_block),
                    ))
                    .on_conflict(checkpoints::chain_id)
                    .do_update()
                    .set(checkpoints::block_number.eq(&to_block))
                    .execute(tx_connection)
                    .await?;

                diesel::result::QueryResult::Ok(())
            }
            .scope_boxed()
        })
        .await
        .map_err(IndexError::UpdateDbTransaction)
}
