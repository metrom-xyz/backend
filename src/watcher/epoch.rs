use diesel::prelude::*;
use diesel_async::{
    pg::AsyncPgConnection,
    pooled_connection::deadpool::{Pool, PoolError},
    RunQueryDsl,
};
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use crate::db::{
    models::{Campaign, Position},
    schema::{campaigns, positions},
    BigUint,
};

#[derive(Error, Debug)]
pub enum EpochError {
    #[error("Could not get database connection from pool")]
    DbConnection(#[from] PoolError),
    #[error("Could not get campaigns and positions from the database")]
    GetCampaignsAndPositions(#[from] diesel::result::Error),
}

pub async fn epoch(
    db_connection_pool: Pool<AsyncPgConnection>,
    chain_id: BigUint,
) -> Result<(), EpochError> {
    tracing::debug!("Getting database connection from pool");
    let mut db_connection = db_connection_pool
        .get()
        .await
        .map_err(|err| EpochError::DbConnection(err))?;

    tracing::debug!("Resolving from block");
    let campaigns = campaigns::table
        .filter(
            campaigns::chain_id
                .eq(chain_id)
                .and(campaigns::update_block.is_not_null()),
        )
        .select(Campaign::as_select())
        .load(&mut db_connection)
        .await
        .map_err(|err| EpochError::GetCampaignsAndPositions(err))?;

    if campaigns.len() > 0 {
        tracing::info!(
            "{} campaign(s) are in an epoch updatable state",
            campaigns.len()
        );
    } else {
        tracing::debug!("No epoch updatable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for campaign in campaigns.into_iter() {
        join_set.spawn(campaign_epoch(db_connection_pool.clone(), campaign).in_current_span());
    }

    tracing::debug!("Waiting for epoch update tasks to finish");
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "An error happened while joining a campaign epoch update task",
                );
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!(
                        error = ?err,
                        "An error happened in a campaign epoch update task",
                    );
                } else {
                    tracing::debug!("Epoch update task finished");
                }
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum ProcessCampaignEpochError {
    #[error("Could not get database connection from pool")]
    DbConnection(#[from] PoolError),
    #[error("Could not get campaigns and positions from the database")]
    GetPositions(#[from] diesel::result::Error),
}

#[tracing::instrument(skip_all, fields(campaign_address = %campaign.address))]
async fn campaign_epoch(
    db_connection_pool: Pool<AsyncPgConnection>,
    campaign: Campaign,
) -> Result<(), ProcessCampaignEpochError> {
    tracing::debug!("Getting database connection from pool");
    let mut db_connection = db_connection_pool
        .get()
        .await
        .map_err(|err| ProcessCampaignEpochError::DbConnection(err))?;

    tracing::debug!("Fetching positions");
    let positions = positions::table
        .filter(
            positions::chain_id
                .eq(&campaign.chain_id)
                .and(positions::campaign_address.eq(&campaign.address)),
        )
        .select(Position::as_select())
        .load(&mut db_connection)
        .await
        .map_err(ProcessCampaignEpochError::GetPositions)?;

    if positions.is_empty() {
        tracing::debug!("No positions available, returning early");
        return Ok(());
    }

    Ok(())
}
