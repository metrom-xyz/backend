use std::sync::Arc;

use anyhow::Context;
use metrom_chain_adapter_client::{ChainAdapterClient, DistributeRewardsBundle};
use metrom_commons::types::{
    chain_scoped_address::ChainScopedAddress,
    chain_type::ChainType,
    merkle_tree::{MerkleTree, RewardAssignment},
    serde::SerdeU256,
};
use serde::Serialize;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::types::campaigns::SnapshottableCampaign;

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Leaf {
    pub account: ChainScopedAddress,
    pub token_address: ChainScopedAddress,
    pub amount: SerdeU256,
}

impl Leaf {
    fn new(assignment: &RewardAssignment, chain_type: ChainType) -> Self {
        Leaf {
            account: ChainScopedAddress::new(chain_type, assignment.account),
            token_address: ChainScopedAddress::new(chain_type, assignment.asset),
            amount: assignment.amount.into(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    timestamp: i64,
    leaves: Vec<Leaf>,
}

#[derive(Clone)]
pub struct SnapshotCampaignsParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub data_manager: Arc<DataManagerClient>,
    pub chain_adapter: Arc<ChainAdapterClient>,
}

pub async fn snapshot_campaigns(params: Arc<SnapshotCampaignsParams>) -> anyhow::Result<()> {
    tracing::info!("Running snapshotter");

    let snapshottable_campaigns = params
        .db
        .get_snapshottable_campaigns(params.chain_type, params.chain_id)
        .await
        .context("Could not get snapshottable campaigns from the database")?;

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
        join_set.spawn(
            snapshot_campaign(
                params.chain_type,
                params.chain_id,
                params.db.clone(),
                params.data_manager.clone(),
                campaign,
            )
            .in_current_span(),
        );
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
            .chain_adapter
            .distribute_rewards(on_chain_updates)
            .await
            .context("Could not update snapshotted campaigns on-chain")?;
    } else {
        tracing::info!("No campaigns are in an on-chain updatable state, returning early");
    }

    Ok(())
}

async fn snapshot_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    data_manager: Arc<DataManagerClient>,
    campaign: SnapshottableCampaign,
) -> anyhow::Result<Option<DistributeRewardsBundle>> {
    let campaign_id = campaign.id;

    let (snapshot_time, reward_assignments) = if campaign.valid {
        let snapshot_time = campaign
            .updated_at
            .with_context(|| format!("No updated at for campaign with id {}", campaign.id))?;

        let reward_assignments = db
            .get_campaign_reward_assignments(chain_type, chain_id, campaign.id)
            .await
            .with_context(|| {
                format!("Could not get reward assignments for campaign with id {campaign_id}")
            })?;

        if reward_assignments.is_empty() {
            db.update_snapshot(chain_type, chain_id, snapshot_time, campaign, vec![], None)
                .await
                .with_context(|| {
                    format!(
                        "Could not update snapshotted campaign with id {campaign_id} in the database"
                    )
                })?;
            return Ok(None);
        }

        (snapshot_time, reward_assignments)
    } else {
        // in case the campaign is invalid we reimbourse its creator for
        // safety reasons

        let mut reimbursements = vec![];
        for distributable in &campaign.distributables {
            if distributable.asset.is_zero() {
                anyhow::bail!(
                    "Trying to reimburse the owner of points campaign with id {}: this is an inconsistent state",
                    campaign.id
                )
            }

            reimbursements.push(RewardAssignment {
                asset: distributable.asset,
                account: chain_type.zero_address(),
                amount: distributable.amount,
            });
        }

        (campaign.created_at, reimbursements)
    };

    let merkle_tree = MerkleTree::new(chain_type, &reward_assignments).with_context(|| {
        format!(
            "Could not build Merkle tree from reward assignments for campaign with id {campaign_id}"
        )
    })?;

    let snapshot = Snapshot {
        timestamp: snapshot_time.and_utc().timestamp(),
        leaves: reward_assignments
            .iter()
            .map(|assignment| Leaf::new(assignment, chain_type))
            .collect(),
    };

    let snapshot_data_hash = data_manager
        .persist_snapshot(snapshot)
        .await
        .with_context(|| {
            format!("Could not persist snapshot on S3 for campaign with id {campaign_id}")
        })?;

    let on_chain_update = DistributeRewardsBundle {
        campaign_id: campaign.id,
        root: merkle_tree.root(),
        data: snapshot_data_hash,
    };

    db.update_snapshot(
        chain_type,
        chain_id,
        snapshot_time,
        campaign,
        reward_assignments,
        Some(merkle_tree),
    )
    .await
    .with_context(|| {
        format!("Could not update snapshotted campaign with id {campaign_id} in the database")
    })?;

    Ok(Some(on_chain_update))
}
