use std::sync::Arc;

use alloy::primitives::{Address, B256};
use chrono::NaiveDateTime;
use metrom_commons::{
    contracts::Metrom::DistributeRewardsBundle,
    types::merkle_tree::{
        reward_assignments_to_leaves, Leaf, MerkleTree, NewRawMerkleTreeError, RewardAssignment,
    },
};
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    data_manager::PersistLeavesError,
    db::{
        campaigns::{SnapshottableCampaign, UpdateSnapshotError},
        ReadDbError,
    },
    tx_manager::{SendTransactionsError, TransactionsManager},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db};

#[derive(Error, Debug)]
pub enum SnapshotError {
    #[error("Could not get snapshottable campaigns from the database")]
    GetSnapshottableCampaigns(#[source] ReadDbError),
    #[error("Could not update on-chain state")]
    OnChain(#[source] SendTransactionsError),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    timestamp: i64,
    leaves: Vec<Leaf>,
}

#[derive(Clone)]
pub struct SnapshotCampaignsParams {
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub data_manager_client: Arc<DataManagerClient>,
    pub tx_manager: Arc<TransactionsManager>,
}

#[tracing::instrument(skip_all, fields(snapshot_time))]
pub async fn snapshot_campaigns(
    time: NaiveDateTime,
    params: Arc<SnapshotCampaignsParams>,
) -> Result<(), SnapshotError> {
    tracing::info!("Running snapshotter");

    let snapshottable_campaigns = params
        .db
        .get_snapshottable_campaigns(params.chain_id)
        .await
        .map_err(SnapshotError::GetSnapshottableCampaigns)?;

    if !snapshottable_campaigns.is_empty() {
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
        join_set.spawn(snapshot_campaign(
            params.chain_id,
            time,
            params.db.clone(),
            params.data_manager_client.clone(),
            campaign,
        ));
    }

    let mut on_chain_updates = vec![];
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    "An error occurred while joining a campaign snapshotting task: {err:?}",
                );
            }
            Ok(task_result) => match task_result {
                Ok(on_chain_update) => {
                    if let Some(on_chain_update) = on_chain_update {
                        on_chain_updates.push(on_chain_update);
                    }
                }
                Err(err) => {
                    tracing::error!("An error occurred in a campaign snapshotting task: {err:?}",);
                }
            },
        };
    }

    let on_chain_updates_len = on_chain_updates.len();
    if on_chain_updates_len > 0 {
        tracing::info!(amount = on_chain_updates_len, "Updating campaigns on-chain");
        params
            .tx_manager
            .update_campaigns(on_chain_updates)
            .await
            .map_err(SnapshotError::OnChain)?;
    } else {
        tracing::info!("No campaigns are in an on-chain updatable state, returning early");
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum SnapshotCampaignError {
    #[error("Trying to snapshot campaign with id {0}, but it has never been updated")]
    NoUpdateTime(B256),
    #[error("Could not get reward assignments from the database")]
    GetRewardAssignments(#[source] ReadDbError),
    #[error("Could not get rewards from the database")]
    GetRewards(#[source] ReadDbError),
    #[error("Could not build a Merkle tree from a reward assignments array")]
    BuildMerkleTree(#[source] NewRawMerkleTreeError),
    #[error("Could not persist leaves data through the data manager API")]
    PersistLeaves(#[source] PersistLeavesError),
    #[error("Could not update snapshot on the database")]
    UpdateDb(#[source] UpdateSnapshotError),
}

async fn snapshot_campaign(
    chain_id: i32,
    time: NaiveDateTime,
    db: Arc<Db>,
    data_manager_client: Arc<DataManagerClient>,
    campaign: SnapshottableCampaign,
) -> Result<Option<DistributeRewardsBundle>, SnapshotCampaignError> {
    let (snapshot_timestamp, reward_assignments) = if campaign.valid {
        let snapshot_timestamp = campaign
            .updated_at
            .ok_or(SnapshotCampaignError::NoUpdateTime(campaign.id))?
            .and_utc()
            .timestamp();

        let reward_assignments = db
            .get_campaign_reward_assignments(chain_id, campaign.id)
            .await
            .map_err(SnapshotCampaignError::GetRewardAssignments)?;

        if reward_assignments.is_empty() {
            db.update_snapshot(chain_id, time, campaign, vec![], None)
                .await
                .map_err(SnapshotCampaignError::UpdateDb)?;
            return Ok(None);
        }

        (snapshot_timestamp, reward_assignments)
    } else {
        // in case the campaign is invalid we reimbourse its creator for
        // safety reasons
        (
            campaign.created_at.and_utc().timestamp(),
            db.get_campaign_rewards(chain_id, campaign.id)
                .await
                .map_err(SnapshotCampaignError::GetRewards)?
                .into_iter()
                .map(|reward| RewardAssignment {
                    token_address: reward.token_address,
                    account: Address::ZERO,
                    amount: reward.amount,
                })
                .collect::<Vec<RewardAssignment>>(),
        )
    };

    let merkle_tree = MerkleTree::from_reward_assignments(&reward_assignments)
        .map_err(SnapshotCampaignError::BuildMerkleTree)?;

    let snapshot = Snapshot {
        timestamp: snapshot_timestamp,
        leaves: reward_assignments_to_leaves(&reward_assignments),
    };

    let snapshot_data_hash = data_manager_client
        .persist_snapshot(snapshot)
        .await
        .map_err(SnapshotCampaignError::PersistLeaves)?;

    let on_chain_update = DistributeRewardsBundle {
        campaignId: campaign.id.into(),
        root: merkle_tree.root().into(),
        data: snapshot_data_hash.into(),
    };

    db.update_snapshot(
        chain_id,
        time,
        campaign,
        reward_assignments,
        Some(merkle_tree),
    )
    .await
    .map_err(SnapshotCampaignError::UpdateDb)?;

    Ok(Some(on_chain_update))
}
