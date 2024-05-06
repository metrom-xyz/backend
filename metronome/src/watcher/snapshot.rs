use std::{collections::HashMap, sync::Arc};

use chrono::NaiveDateTime;
use ethers::contract::ContractError;
use lazy_static::lazy_static;
use metrom_commons::{
    Address, BigUint, Campaign, Claim, MerkleTree, NewRawMerkleTreeError, Position, RawMerkleTree,
    Reward,
};
use num_traits::FromPrimitive;
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use crate::{
    contracts::metrom::DistributeRewardsBundle,
    db::{MetromDb, ReadDbError, WriteDbError},
    s3::S3Client,
    types::{MetromContract, Signer},
};

const BYTES32_1: [u8; 32] = [1; 32];

lazy_static! {
    static ref MILLION_BIG_UINT: BigUint =
        BigUint(num_bigint::BigUint::from_u64(1_000_000).unwrap());
}

#[derive(Debug, Serialize)]
struct TokenAmount {
    token: Address,
    amount: BigUint,
}

#[derive(Debug, Serialize)]
pub struct WeightedLp {
    pub address: Address,
    pub weight: BigUint,
}

#[derive(Error, Debug)]
pub enum SnapshotError {
    #[error("Could not get snapshottable campaigns from the database")]
    GetSnapshottableCampaigns(#[source] ReadDbError),
    #[error("Could not batch update the campaigns on-chain")]
    BatchUpdate(#[source] ContractError<Signer>),
}

#[tracing::instrument(skip_all, fields(chain_id = %chain_id, snapshot_time))]
pub async fn snapshot<D: MetromDb>(
    db: D,
    s3: Arc<S3Client>,
    updater_contract: Arc<MetromContract>,
    chain_id: BigUint,
    snapshot_time: NaiveDateTime,
) -> Result<(), SnapshotError> {
    tracing::info!("Running snapshotter");

    let snapshottable_campaigns = db
        .get_snapshottable_campaigns(&chain_id)
        .await
        .map_err(SnapshotError::GetSnapshottableCampaigns)?;

    if snapshottable_campaigns.len() > 0 {
        tracing::info!(
            "{} campaign(s) are in a snapshottable state",
            snapshottable_campaigns.len()
        );
    } else {
        tracing::info!("No snapshottable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for campaign in snapshottable_campaigns.into_iter() {
        join_set.spawn(
            snapshot_campaign(db.clone(), s3.clone(), campaign, snapshot_time).in_current_span(),
        );
    }

    let mut on_chain_updates = vec![];
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "An error occurred while joining a campaign snapshotting task",
                );
            }
            Ok(task_result) => match task_result {
                Ok(on_chain_update) => {
                    if let Some(on_chain_update) = on_chain_update {
                        on_chain_updates.push(on_chain_update);
                    }
                }
                Err(err) => {
                    tracing::error!(
                        error = ?err,
                        "An error occurred in a campaign snapshotting task",
                    );
                }
            },
        };
    }

    let on_chain_updates_len = on_chain_updates.len();
    if on_chain_updates_len > 0 {
        tracing::info!(amount = on_chain_updates_len, "Updating campaigns on-chain");
    } else {
        tracing::info!("No campaigns are in an on-chain updatable state, returning early");
    }

    // FIXME: this should probably be automatically retried in case an error happens
    updater_contract
        .distribute_rewards(on_chain_updates)
        .send()
        .await
        .map_err(SnapshotError::BatchUpdate)?;

    Ok(())
}

#[derive(Error, Debug)]
pub enum SnapshotCampaignError {
    #[error("Could not get campaign rewards from the database")]
    GetRewards(#[source] ReadDbError),
    #[error("The campaign has no rewards, this is an inconsistent state")]
    NoRewards,
    #[error("Could not get campaign non zero weight positions from the database")]
    GetNonZeroWeigthPositions(#[source] ReadDbError),
    #[error("Could not determine total campaign seconds duration")]
    CampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not determine campaign seconds duration until epoch")]
    EpochDuration(#[source] GetElapsedSecondsError),
    #[error("Could not update snapshot on the database")]
    UpdateDb(#[source] WriteDbError),
    #[error("Could not build a Merkle tree from claims array")]
    BuildMerkleTree(#[source] NewRawMerkleTreeError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id, snapshot_time))]
async fn snapshot_campaign<D: MetromDb>(
    db: D,
    // FIXME: actually back up stuff on S3 if needed
    _s3: Arc<S3Client>,
    campaign: Campaign,
    snapshot_time: NaiveDateTime,
) -> Result<Option<DistributeRewardsBundle>, SnapshotCampaignError> {
    let positions = db
        .get_campaign_non_zero_weight_positions(&campaign)
        .await
        .map_err(SnapshotCampaignError::GetNonZeroWeigthPositions)?;
    if positions.is_empty() {
        db.update_snapshot(&campaign, vec![], None)
            .await
            .map_err(SnapshotCampaignError::UpdateDb)?;
        tracing::debug!("Updated campaign snapshot on the database early (no positions)");
        return Ok(None);
    }

    let weighted_lps = get_weighted_lps(positions);

    let rewards = db
        .get_campaign_rewards(&campaign)
        .await
        .map_err(SnapshotCampaignError::GetRewards)?;
    if rewards.is_empty() {
        Err(SnapshotCampaignError::NoRewards)?;
    }

    let campaign_seconds = get_elapsed_seconds(campaign.from, campaign.to)
        .map_err(SnapshotCampaignError::CampaignDuration)?;
    let snapshot_seconds = get_elapsed_seconds(campaign.from, snapshot_time)
        .map_err(SnapshotCampaignError::EpochDuration)?;
    let campaign_progress = get_campaign_progress(snapshot_seconds, campaign_seconds);
    tracing::info!(campaign_progress = %campaign_progress, "Calculated campaign progress");

    let adjusted_rewards = get_adjusted_rewards(&rewards, campaign_progress.clone());

    let claims = weighted_lps
        .into_iter()
        .flat_map(|weighted_lp| {
            adjusted_rewards
                .iter()
                .map(|adjusted_reward| Claim {
                    chain_id: campaign.chain_id.clone(),
                    campaign_id: campaign.id.clone(),
                    account: weighted_lp.address,
                    token: adjusted_reward.token,
                    amount: adjusted_reward.amount.clone() * weighted_lp.weight.clone()
                        / MILLION_BIG_UINT.clone(),
                })
                .collect::<Vec<Claim>>()
        })
        .collect::<Vec<Claim>>();
    tracing::info!(
        claims_amount = claims.len(),
        "Claims constructed for campaign"
    );

    // FIXME: should we keep this?
    // s3.update_snapshot(&campaign, &snapshot_time, &leaves)
    //     .await
    //     .map_err(SnapshotCampaignError::UpdateSnapshot)?;

    let merkle_tree = MerkleTree {
        chain_id: campaign.chain_id.clone(),
        campaign_id: campaign.id.clone(),
        data: RawMerkleTree::from_claims(&claims)
            .map_err(SnapshotCampaignError::BuildMerkleTree)?,
    };

    let on_chain_update = DistributeRewardsBundle {
        campaign_id: *campaign.id.clone(),
        root: *merkle_tree.data.root(),
        // FIXME: this should actually be the hash of the data,
        // this is just placeholder
        data: BYTES32_1,
    };

    db.update_snapshot(&campaign, claims, Some(merkle_tree))
        .await
        .map_err(SnapshotCampaignError::UpdateDb)?;
    tracing::debug!("Updated campaign snapshot on the database");

    Ok(Some(on_chain_update))
}

#[tracing::instrument(skip_all)]
pub fn get_weighted_lps(positions: Vec<Position>) -> Vec<WeightedLp> {
    let total_weight = positions.iter().fold(BigUint::zero(), |weight, position| {
        weight + position.weight.clone()
    });

    let mut lp_weights: HashMap<Address, BigUint> = HashMap::new();
    for position in positions.iter() {
        let weight = position.weight.clone() * MILLION_BIG_UINT.clone() / total_weight.clone();
        if let Some(lp_weight) = lp_weights.get_mut(&position.owner) {
            *lp_weight += weight;
        } else {
            lp_weights.insert(position.owner, weight);
        }
    }

    lp_weights
        .into_iter()
        .map(|(lp, weight)| WeightedLp {
            address: lp,
            weight,
        })
        .collect::<Vec<WeightedLp>>()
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
) -> Result<BigUint, GetElapsedSecondsError> {
    let duration_seconds = to.signed_duration_since(from).num_seconds();
    if duration_seconds < 0 {
        Err(GetElapsedSecondsError::Negative)
    } else {
        Ok(BigUint(
            num_bigint::BigUint::from_i64(duration_seconds)
                .ok_or(GetElapsedSecondsError::ConvertBigUint)?,
        ))
    }
}

fn get_campaign_progress(elapsed_seconds: BigUint, total_duration_seconds: BigUint) -> BigUint {
    let progress = elapsed_seconds * MILLION_BIG_UINT.clone() / total_duration_seconds;
    if progress > MILLION_BIG_UINT.clone() {
        MILLION_BIG_UINT.clone()
    } else {
        progress
    }
}

fn get_adjusted_rewards(rewards: &Vec<Reward>, campaign_progress: BigUint) -> Vec<TokenAmount> {
    rewards
        .iter()
        .map(|reward| TokenAmount {
            token: reward.token,
            amount: reward.amount.clone() * campaign_progress.clone() / MILLION_BIG_UINT.clone(),
        })
        .collect()
}
