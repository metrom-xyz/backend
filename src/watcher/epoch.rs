use std::{collections::HashMap, sync::Arc};

use chrono::NaiveDateTime;
use diesel::prelude::*;
use diesel_async::{
    pg::AsyncPgConnection,
    pooled_connection::deadpool::{Pool, PoolError},
    RunQueryDsl,
};
use lazy_static::lazy_static;
use num_traits::FromPrimitive;
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use crate::{
    db::{
        self,
        models::{Campaign, Position, Reward},
        schema::{campaigns, positions, rewards},
        Address,
    },
    s3_client::{PutObjectError, S3Client},
};

lazy_static! {
    static ref MILLION_BIG_UINT: db::BigUint =
        db::BigUint(num_bigint::BigUint::from_u64(1_000_000).unwrap());
}

#[derive(Debug, Serialize)]
struct TokenAmount {
    token: Address,
    amount: db::BigUint,
}

#[derive(Debug, Serialize)]
struct Leaf {
    lp: Address,
    rewards: Vec<TokenAmount>,
}

#[derive(Error, Debug)]
pub enum EpochError {
    #[error("Could not get database connection from pool")]
    DbConnection(#[from] PoolError),
    #[error("Could not get campaigns and positions from the database")]
    GetCampaignsAndPositions(#[from] diesel::result::Error),
}

pub async fn epoch(
    db_connection_pool: Pool<AsyncPgConnection>,
    s3_client: Arc<S3Client>,
    chain_id: db::BigUint,
    epoch_time: NaiveDateTime,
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
        join_set.spawn(
            campaign_epoch(
                db_connection_pool.clone(),
                s3_client.clone(),
                campaign,
                epoch_time,
            )
            .in_current_span(),
        );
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
pub enum CampaignEpochError {
    #[error("Could not get database connection from pool")]
    DbConnection(#[from] PoolError),
    #[error("Could not get campaign rewards from the database")]
    GetRewards(#[source] diesel::result::Error),
    #[error("The campaign has no rewards, this is an inconsistent state")]
    NoRewards,
    #[error("Could not get campaign positions from the database")]
    GetPositions(#[source] diesel::result::Error),
    #[error("Could not determine total campaign seconds duration")]
    CampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not determine campaign seconds duration until epoch")]
    EpochDuration(#[source] GetElapsedSecondsError),
    #[error("Could not upload data to S3 bucket")]
    S3Upload(#[source] PutObjectError),
}

#[tracing::instrument(skip_all, fields(campaign_address = %campaign.address))]
async fn campaign_epoch(
    db_connection_pool: Pool<AsyncPgConnection>,
    s3_client: Arc<S3Client>,
    campaign: Campaign,
    epoch_time: NaiveDateTime,
) -> Result<(), CampaignEpochError> {
    tracing::debug!("Getting database connection from pool");
    let mut db_connection = db_connection_pool
        .get()
        .await
        .map_err(|err| CampaignEpochError::DbConnection(err))?;

    tracing::debug!("Fetching rewards");
    let rewards = rewards::table
        .filter(
            rewards::chain_id
                .eq(&campaign.chain_id)
                .and(rewards::campaign_address.eq(&campaign.address)),
        )
        .select(Reward::as_select())
        .load(&mut db_connection)
        .await
        .map_err(CampaignEpochError::GetRewards)?;

    if rewards.is_empty() {
        Err(CampaignEpochError::NoRewards)?;
    }

    tracing::debug!("Fetching non-zero weight positions");
    let positions = positions::table
        .filter(
            positions::chain_id
                .eq(&campaign.chain_id)
                .and(positions::campaign_address.eq(&campaign.address))
                .and(positions::weight.gt(db::BigUint::zero())),
        )
        .select(Position::as_select())
        .load(&mut db_connection)
        .await
        .map_err(CampaignEpochError::GetPositions)?;

    if positions.is_empty() {
        tracing::debug!("No non-zero weight positions available, returning early");
        return Ok(());
    }

    let campaign_seconds = get_elapsed_seconds(campaign.from, campaign.to)
        .map_err(CampaignEpochError::CampaignDuration)?;
    let epoch_seconds = get_elapsed_seconds(campaign.from, epoch_time)
        .map_err(CampaignEpochError::EpochDuration)?;
    let campaign_progress = get_campaign_progress(epoch_seconds, campaign_seconds);
    let adjusted_rewards = get_adjusted_rewards(&rewards, campaign_progress);

    let total_weight = positions
        .iter()
        .fold(db::BigUint::zero(), |weight, position| {
            weight + position.weight.clone()
        });

    let mut lp_weights: HashMap<Address, db::BigUint> = HashMap::new();
    for position in positions.iter() {
        let weight = position.weight.clone() * MILLION_BIG_UINT.clone() / total_weight.clone();
        if let Some(lp_weight) = lp_weights.get_mut(&position.owner) {
            *lp_weight += weight;
        } else {
            lp_weights.insert(position.owner, weight);
        }
    }

    let leaves = lp_weights
        .into_iter()
        .map(|(lp, weight)| {
            let rewards = adjusted_rewards
                .iter()
                .map(|adjusted_reward| TokenAmount {
                    token: adjusted_reward.token,
                    amount: adjusted_reward.amount.clone() * weight.clone()
                        / MILLION_BIG_UINT.clone(),
                })
                .collect();
            Leaf { lp, rewards }
        })
        .collect::<Vec<Leaf>>();

    s3_client
        .put_json(
            format!("{}/{}/data.json", campaign.chain_id, campaign.address),
            leaves,
        )
        .await
        .map_err(CampaignEpochError::S3Upload)?;

    // TODO: calculate Merkle root and update the smart contract

    Ok(())
}

#[derive(Error, Debug)]
pub enum GetElapsedSecondsError {
    #[error("The duration from the given from to the given to is negative")]
    Negative,
    #[error("Could not convert seconds amount to BigUint")]
    ConvertBigUint,
}

fn get_elapsed_seconds(
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<db::BigUint, GetElapsedSecondsError> {
    let duration_seconds = to.signed_duration_since(from).num_seconds();
    if duration_seconds < 0 {
        Err(GetElapsedSecondsError::Negative)
    } else {
        Ok(db::BigUint(
            num_bigint::BigUint::from_i64(duration_seconds)
                .ok_or(GetElapsedSecondsError::ConvertBigUint)?,
        ))
    }
}

fn get_campaign_progress(
    elapsed_seconds: db::BigUint,
    total_duration_seconds: db::BigUint,
) -> db::BigUint {
    let progress = elapsed_seconds * MILLION_BIG_UINT.clone() / total_duration_seconds;
    if progress > MILLION_BIG_UINT.clone() {
        MILLION_BIG_UINT.clone()
    } else {
        progress
    }
}

fn get_adjusted_rewards(rewards: &Vec<Reward>, campaign_progress: db::BigUint) -> Vec<TokenAmount> {
    rewards
        .iter()
        .map(|reward| TokenAmount {
            token: reward.token,
            amount: reward.amount.clone() * campaign_progress.clone() / MILLION_BIG_UINT.clone(),
        })
        .collect()
}
