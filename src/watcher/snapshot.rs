use std::{collections::HashMap, sync::Arc};

use chrono::NaiveDateTime;
use ethers::{
    abi::{AbiEncode, Tokenizable},
    contract::ContractError,
    types::U256,
    utils::keccak256,
};
use lazy_static::lazy_static;
use num_traits::FromPrimitive;
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use crate::{
    contracts::metrom::DistributeRewardsBundle,
    db::{MetromDb, ReadDbError, WriteDbError},
    s3::{S3Client, UpdateSnapshotError},
    types::{Address, BigUint, Campaign, MetromContract, Position, Reward, Signer},
};

const BYTES32_NULL: [u8; 32] = [0; 32];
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

#[derive(Debug, Serialize)]
struct Leaf {
    pub lp: Address,
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Error, Debug)]
pub enum SnapshotError {
    #[error("Could not get snapshottable campaigns from the database")]
    GetSnapshottableCampaigns(#[source] ReadDbError),
    #[error("Could not batch update the campaigns on-chain")]
    BatchUpdate(#[source] ContractError<Signer>),
    #[error("Could not remove ended campaigns from the database")]
    RemoveCampaigns(#[source] WriteDbError),
}

pub async fn snapshot<D: MetromDb>(
    db: D,
    s3: Arc<S3Client>,
    updater_contract: Arc<MetromContract>,
    chain_id: BigUint,
    snapshot_time: NaiveDateTime,
) -> Result<(), SnapshotError> {
    tracing::info!("Running snapshotter");

    tracing::debug!("Resolving from block");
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
        tracing::debug!("No snapshottable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for campaign in snapshottable_campaigns.into_iter() {
        join_set.spawn(
            snapshot_campaign(db.clone(), s3.clone(), campaign, snapshot_time).in_current_span(),
        );
    }

    let mut updates = vec![];
    tracing::debug!("Waiting for snapshotting tasks to finish");
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "An error occurred while joining a campaign snapshotting task",
                );
            }
            Ok(task_result) => {
                match task_result {
                    Ok(Some(update)) => {
                        updates.push(update);
                    }
                    Err(err) => {
                        tracing::error!(
                            error = ?err,
                            "An error occurred in a campaign snapshotting task",
                        );
                    }
                    _ => {}
                }
                tracing::debug!("Snapshotting task finished");
            }
        };
    }

    let updates_len = updates.len();
    if updates_len > 0 {
        tracing::debug!(
            amount = updates_len,
            "Some campaigns are in an Merkle root updatable state"
        );
    } else {
        tracing::debug!("No campaigns are in a Merkle root updatable state, returning early");
    }

    let (on_chain_updates, ended_campaigns) =
        updates
            .into_iter()
            .fold((vec![], vec![]), |mut acc, update| {
                acc.0.push(update.on_chain_rewards_distribution);
                if update.ended {
                    acc.1.push(update.campaign);
                }
                acc
            });

    // FIXME: this should probably be automatically retried in case an error happens
    updater_contract
        .distribute_rewards(on_chain_updates)
        .send()
        .await
        .map_err(SnapshotError::BatchUpdate)?;

    db.remove_campaigns(ended_campaigns)
        .await
        .map_err(SnapshotError::RemoveCampaigns)
}

#[derive(Error, Debug)]
pub enum SnapshotCampaignError {
    #[error("Could not get campaign rewards from the database")]
    GetRewards(#[source] ReadDbError),
    #[error("The campaign has no rewards, this is an inconsistent state")]
    NoRewards,
    #[error("The campaign has no positions, this is an inconsistent state")]
    NoPositions,
    #[error("Could not get campaign non zero weight positions from the database")]
    GetNonZeroWeigthPositions(#[source] ReadDbError),
    #[error("Could not determine total campaign seconds duration")]
    CampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not determine campaign seconds duration until epoch")]
    EpochDuration(#[source] GetElapsedSecondsError),
    #[error("Could not update S3 snapshot")]
    UpdateSnapshot(#[source] UpdateSnapshotError),
    #[error("Could not convert campaign id to bytes32")]
    CampaignIdToBytes32,
}

pub struct CampaignSnapshotOutput {
    pub campaign: Campaign,
    pub on_chain_rewards_distribution: DistributeRewardsBundle,
    pub ended: bool,
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id))]
async fn snapshot_campaign<D: MetromDb>(
    db: D,
    s3: Arc<S3Client>,
    campaign: Campaign,
    snapshot_time: NaiveDateTime,
) -> Result<Option<CampaignSnapshotOutput>, SnapshotCampaignError> {
    tracing::debug!("Fetching non-zero weight positions");
    let positions = db
        .get_campaign_non_zero_weight_positions(&campaign)
        .await
        .map_err(SnapshotCampaignError::GetNonZeroWeigthPositions)?;

    if positions.is_empty() {
        Err(SnapshotCampaignError::NoPositions)?;
    }

    tracing::debug!("Getting weighted LPs");
    let weighted_lps = get_weighted_lps(positions);

    tracing::debug!("Fetching rewards");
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
    let adjusted_rewards = get_adjusted_rewards(&rewards, campaign_progress.clone());

    let leaves = weighted_lps
        .into_iter()
        .flat_map(|weighted_lp| {
            adjusted_rewards
                .iter()
                .map(|adjusted_reward| Leaf {
                    lp: weighted_lp.address,
                    token: adjusted_reward.token,
                    amount: adjusted_reward.amount.clone() * weighted_lp.weight.clone()
                        / MILLION_BIG_UINT.clone(),
                })
                .collect::<Vec<Leaf>>()
        })
        .collect::<Vec<Leaf>>();

    s3.update_snapshot(&campaign, &snapshot_time, &leaves)
        .await
        .map_err(SnapshotCampaignError::UpdateSnapshot)?;

    let campaign_id_bytes32 = campaign
        .id
        .clone()
        .to_bytes32()
        .ok_or(SnapshotCampaignError::CampaignIdToBytes32)?;

    Ok(get_merkle_root(leaves)
        .map(|root| DistributeRewardsBundle {
            campaign_id: campaign_id_bytes32,
            root: root,
            // FIXME: this should actually be the hash of the data,
            // this is just placeholder
            data: BYTES32_1,
        })
        .map(|on_chain_rewards_distribution| CampaignSnapshotOutput {
            campaign,
            on_chain_rewards_distribution,
            ended: campaign_progress == *MILLION_BIG_UINT,
        }))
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

fn get_merkle_root(leaves: Vec<Leaf>) -> Option<[u8; 32]> {
    if leaves.is_empty() {
        None
    } else {
        let mut initial_nodes = leaves
            .into_iter()
            .map(|leaf| {
                let encoded = [
                    leaf.lp.into_token(),
                    leaf.token.into_token(),
                    U256::from_big_endian(&leaf.amount.to_bytes_be()).into_token(),
                ]
                .encode();
                keccak256(keccak256(encoded).to_vec())
            })
            .collect::<Vec<[u8; 32]>>();
        initial_nodes.sort();
        if initial_nodes.len() % 2 != 0 {
            initial_nodes.push(initial_nodes.last().cloned().unwrap())
        }

        let initial_nodes_len = initial_nodes.len();
        let tree_size = initial_nodes_len * 2 - 1;
        let mut tree = vec![BYTES32_NULL; tree_size - initial_nodes_len];

        for node in initial_nodes.into_iter().rev() {
            tree.push(node);
        }

        for i in (0..tree_size - initial_nodes_len).rev() {
            let a = tree[i * 2 + 2];
            let b = tree[i * 2 + 1];
            tree[i] = keccak256(if a < b {
                [a, b].concat()
            } else {
                [b, a].concat()
            });
        }

        Some(tree[0])
    }
}
