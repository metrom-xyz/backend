use std::sync::Arc;

use chrono::NaiveDateTime;
use ethers::{
    middleware::signer::SignerMiddlewareError,
    providers::{Http, Middleware, Provider, ProviderError},
    signers::LocalWallet,
};
use metrom_commons::types::{
    claims_to_leaves, Address, BigUint, Campaign, Claim, MerkleTree, NewRawMerkleTreeError,
    RawMerkleTree,
};
use serde::Serialize;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing_futures::Instrument;

use crate::{
    contracts::metrom::DistributeRewardsBundle,
    data_manager::{DataManager, PersistLeavesError},
    db::{MetromDb, ReadDbError, WriteDbError},
    types::{MetromContract, Signer},
};

#[derive(Debug, Serialize)]
pub struct WeightedLp {
    pub address: Address,
    pub weight: BigUint,
}

#[derive(Error, Debug)]
pub enum SnapshotError {
    #[error("Could not get snapshottable campaigns from the database")]
    GetSnapshottableCampaigns(#[source] ReadDbError),
    #[error("Could not send on-chain batch update tx")]
    SendTx(#[source] SignerMiddlewareError<Arc<Provider<Http>>, LocalWallet>),
    #[error("The on-chain batch update tx failed")]
    Tx(#[source] ProviderError),
}

#[tracing::instrument(skip_all, fields(snapshot_time))]
pub async fn snapshot<D: MetromDb, DM: DataManager>(
    time: NaiveDateTime,
    db: D,
    data_manager_client: Arc<DM>,
    metrom_contract: Arc<MetromContract>,
    campaigns_updater_signer: Arc<Signer>,
) -> Result<(), SnapshotError> {
    tracing::info!("Running snapshotter");

    let snapshottable_campaigns = db
        .get_snapshottable_campaigns()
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
            snapshot_campaign(time, db.clone(), data_manager_client.clone(), campaign)
                .in_current_span(),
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
        campaigns_updater_signer
            .send_transaction(
                metrom_contract.distribute_rewards(on_chain_updates).tx,
                None,
            )
            .await
            .map_err(SnapshotError::SendTx)?
            .await
            .map_err(SnapshotError::Tx)?;
    } else {
        tracing::info!("No campaigns are in an on-chain updatable state, returning early");
    }

    Ok(())
}

#[derive(Error, Debug)]
pub enum SnapshotCampaignError {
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

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id, snapshot_time))]
async fn snapshot_campaign<D: MetromDb, DM: DataManager>(
    time: NaiveDateTime,
    db: D,
    data_manager_client: Arc<DM>,
    campaign: Campaign,
) -> Result<Option<DistributeRewardsBundle>, SnapshotCampaignError> {
    // in case the campaign is invalid we reimbourse its creator for
    // safety reasons

    let claims = if campaign.valid {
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

        reward_assignments
            .into_iter()
            .map(|assignment| assignment.into())
            .collect::<Vec<Claim>>()
    } else {
        db.get_campaign_rewards(&campaign)
            .await
            .map_err(SnapshotCampaignError::GetRewards)?
            .into_iter()
            .map(|reward| reward.into())
            .collect::<Vec<Claim>>()
    };

    let merkle_tree = MerkleTree {
        campaign_id: campaign.id.clone(),
        data: RawMerkleTree::from_claims(&claims)
            .map_err(SnapshotCampaignError::BuildMerkleTree)?,
    };

    let leaves_data_hash = data_manager_client
        .persist_leaves(&claims_to_leaves(&claims))
        .await
        .map_err(SnapshotCampaignError::PersistLeaves)?;

    let on_chain_update = DistributeRewardsBundle {
        campaign_id: *campaign.id.clone(),
        root: *merkle_tree.data.root(),
        data: *leaves_data_hash,
    };

    db.update_snapshot(time, &campaign, claims, Some(merkle_tree))
        .await
        .map_err(SnapshotCampaignError::UpdateDb)?;
    tracing::debug!("Updated campaign snapshot on the database");

    Ok(Some(on_chain_update))
}
