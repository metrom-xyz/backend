use std::sync::Arc;

use chrono::NaiveDateTime;
use metrom_commons::types::{
    claims_to_leaves, Address, BigUint, Bytes32, Campaign, Claim, Leaf, MerkleTree,
    NewRawMerkleTreeError, RawMerkleTree,
};
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::{
    contract::Metrom::DistributeRewardsBundle,
    data_manager::PersistLeavesError,
    db::{ReadDbError, WriteDbError},
    tx_manager::{SendTransactionsError, TransactionsManager},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db};

#[derive(Debug, Serialize)]
pub struct WeightedLp {
    pub address: Address,
    pub weight: BigUint,
}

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
    pub chain_id: BigUint,
    pub db: Db,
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
        .get_snapshottable_campaigns(&params.chain_id)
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
            time,
            params.chain_id.clone(),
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
    NoUpdateTime(Bytes32),
    #[error("Could not get reward assignments from the database")]
    GetRewardAssignments(#[source] ReadDbError),
    #[error("Could not get rewards from the database")]
    GetRewards(#[source] ReadDbError),
    #[error("Could not build a Merkle tree from claims array")]
    BuildMerkleTree(#[source] NewRawMerkleTreeError),
    #[error("Could not persist leaves data through the data manager API")]
    PersistLeaves(#[source] PersistLeavesError),
    #[error("Could not update snapshot on the database")]
    UpdateDb(#[source] WriteDbError),
}

async fn snapshot_campaign(
    time: NaiveDateTime,
    chain_id: BigUint,
    db: Db,
    data_manager_client: Arc<DataManagerClient>,
    campaign: Campaign,
) -> Result<Option<DistributeRewardsBundle>, SnapshotCampaignError> {
    let (snapshot_timestamp, claims) = if campaign.valid {
        let snapshot_timestamp = campaign
            .updated_at
            .ok_or(SnapshotCampaignError::NoUpdateTime(campaign.id))?
            .and_utc()
            .timestamp();

        let reward_assignments = db
            .get_campaign_ongoing_reward_assignments(&campaign)
            .await
            .map_err(SnapshotCampaignError::GetRewardAssignments)?;

        if reward_assignments.is_empty() {
            db.update_snapshot(time, &campaign, vec![], None)
                .await
                .map_err(SnapshotCampaignError::UpdateDb)?;
            return Ok(None);
        }

        (
            snapshot_timestamp,
            reward_assignments
                .into_iter()
                .map(|assignment| assignment.into())
                .collect::<Vec<Claim>>(),
        )
    } else {
        // in case the campaign is invalid we reimbourse its creator for
        // safety reasons
        (
            campaign.created_at.and_utc().timestamp(),
            db.get_campaign_rewards(&campaign)
                .await
                .map_err(SnapshotCampaignError::GetRewards)?
                .into_iter()
                .map(|reward| reward.into())
                .collect::<Vec<Claim>>(),
        )
    };

    let merkle_tree = MerkleTree {
        chain_id,
        campaign_id: campaign.id,
        data: RawMerkleTree::from_claims(&claims)
            .map_err(SnapshotCampaignError::BuildMerkleTree)?,
    };

    let snapshot = Snapshot {
        timestamp: snapshot_timestamp,
        leaves: claims_to_leaves(&claims),
    };

    let snapshot_data_hash = data_manager_client
        .persist_snapshot(snapshot)
        .await
        .map_err(SnapshotCampaignError::PersistLeaves)?;

    let on_chain_update = DistributeRewardsBundle {
        campaignId: campaign.id.into(),
        root: merkle_tree.data.root().into(),
        data: snapshot_data_hash.into(),
    };

    db.update_snapshot(time, &campaign, claims, Some(merkle_tree))
        .await
        .map_err(SnapshotCampaignError::UpdateDb)?;

    Ok(Some(on_chain_update))
}
