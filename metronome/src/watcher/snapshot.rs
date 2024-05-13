use std::sync::Arc;

use chrono::NaiveDateTime;
use ethers::contract::ContractError;
use metrom_commons::{
    Address, BigUint, Campaign, Claim, MerkleTree, NewRawMerkleTreeError, RawMerkleTree,
};
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use crate::{
    contracts::metrom::DistributeRewardsBundle,
    db::{MetromDb, ReadDbError, WriteDbError},
    s3::{S3Client, UploadSnapshotError},
    types::{MetromContract, Signer},
};

const BYTES32_1: [u8; 32] = [1; 32];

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
    timestamp: NaiveDateTime,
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
            snapshot_campaign(db.clone(), s3.clone(), campaign, timestamp).in_current_span(),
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

#[derive(Serialize)]
struct SerializableClaim {
    pub account: Address,
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Error, Debug)]
pub enum SnapshotCampaignError {
    #[error("Could not get reward assignments from the database")]
    GetRewardAssignments(#[source] ReadDbError),
    #[error("Could not build a Merkle tree from claims array")]
    BuildMerkleTree(#[source] NewRawMerkleTreeError),
    #[error("Could not upload snapshot data to S3")]
    S3Upload(#[source] UploadSnapshotError),
    #[error("Could not update snapshot on the database")]
    UpdateDb(#[source] WriteDbError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id, snapshot_time))]
async fn snapshot_campaign<D: MetromDb>(
    db: D,
    s3: Arc<S3Client>,
    campaign: Campaign,
    timestamp: NaiveDateTime,
) -> Result<Option<DistributeRewardsBundle>, SnapshotCampaignError> {
    let reward_assignments = db
        .get_campaign_ongoing_reward_assignments(&campaign)
        .await
        .map_err(SnapshotCampaignError::GetRewardAssignments)?;

    if reward_assignments.is_empty() {
        db.update_snapshot(&campaign, vec![], None)
            .await
            .map_err(SnapshotCampaignError::UpdateDb)?;
        return Ok(None);
    }

    let claims = reward_assignments
        .into_iter()
        .map(|assignment| assignment.to_claim())
        .collect::<Vec<Claim>>();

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

    s3.upload_snapshot(
        &campaign,
        &timestamp,
        &claims
            .iter()
            .map(|claim| SerializableClaim {
                account: claim.account,
                token: claim.token,
                amount: claim.amount.clone(),
            })
            .collect::<Vec<SerializableClaim>>(),
    )
    .await
    .map_err(SnapshotCampaignError::S3Upload)?;

    db.update_snapshot(&campaign, claims, Some(merkle_tree))
        .await
        .map_err(SnapshotCampaignError::UpdateDb)?;
    tracing::debug!("Updated campaign snapshot on the database");

    Ok(Some(on_chain_update))
}
