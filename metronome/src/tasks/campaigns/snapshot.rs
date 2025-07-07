use std::sync::Arc;

use alloy::{
    primitives::{Address, B256, U256},
    sol_types::SolCall,
};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    contracts::{
        Metrom::{DistributeRewardsBundle, RewardAmount, resolvedReimbursementFeeByCampaignCall},
        Multicall3::Call3,
        Multicall3Client,
    },
    types::merkle_tree::{Leaf, MerkleTree, RewardAssignment, reward_assignments_to_leaves},
};
use serde::Serialize;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{tx_manager::TransactionsManager, types::campaigns::SnapshottableCampaign};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db};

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
    pub multicall_contract: Arc<Multicall3Client>,
    pub metrom_contract_address: Address,
    pub reimbursement_fee_enabled: bool,
}

pub async fn snapshot_campaigns(params: Arc<SnapshotCampaignsParams>) -> anyhow::Result<()> {
    tracing::info!("Running snapshotter");

    let snapshottable_campaigns = params
        .db
        .get_snapshottable_campaigns(params.chain_id)
        .in_current_span()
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

    let snapshottable_campaigns_len = snapshottable_campaigns.len();
    let resolved_reimbursement_fees = if params.reimbursement_fee_enabled {
        let fees = fetch_resolved_reimbursement_fees(
            snapshottable_campaigns
                .iter()
                .map(|campaign| campaign.id)
                .collect(),
            params.metrom_contract_address,
            params.multicall_contract.clone(),
        )
        .await?;

        let fees_len = fees.len();
        if fees_len != snapshottable_campaigns_len {
            anyhow::bail!(
                "Inconsistent campaign ids and resolved reimbursement fees array lengths ({snapshottable_campaigns_len} vs {fees_len}))"
            );
        }

        fees
    } else {
        vec![U256::ZERO; snapshottable_campaigns_len]
    };

    let mut resolved_reimbursement_fees_iter = resolved_reimbursement_fees.into_iter();

    let mut join_set = JoinSet::new();
    for campaign in snapshottable_campaigns.into_iter() {
        join_set.spawn(
            snapshot_campaign(
                params.chain_id,
                params.db.clone(),
                params.data_manager_client.clone(),
                campaign,
                // safe to unwrap due to the previous length check
                resolved_reimbursement_fees_iter.next().unwrap(),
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
            .tx_manager
            .update_campaigns(on_chain_updates)
            .in_current_span()
            .await
            .context("Could not update snapshotted campaigns on-chain")?;
    } else {
        tracing::info!("No campaigns are in an on-chain updatable state, returning early");
    }

    Ok(())
}

async fn fetch_resolved_reimbursement_fees(
    campaign_ids: Vec<B256>,
    metrom_contract_address: Address,
    multicall3_contract: Arc<Multicall3Client>,
) -> anyhow::Result<Vec<U256>> {
    let mut calls = vec![];

    for id in campaign_ids.into_iter() {
        calls.push(Call3 {
            target: metrom_contract_address,
            callData: resolvedReimbursementFeeByCampaignCall::new((id,))
                .abi_encode()
                .into(),
            allowFailure: false,
        });
    }

    let raw_resolved_fees = multicall3_contract
        .aggregate3(calls)
        .call()
        .await
        .context("Could not fetch resolved fees using multicall")?;

    let mut resolved_fees = vec![];
    for raw_resolved_fee in raw_resolved_fees.into_iter() {
        let resolved_fee: U256 =
            resolvedReimbursementFeeByCampaignCall::abi_decode_returns_validate(
                &raw_resolved_fee.returnData,
            )
            .context("Could not ABI-decode resolved fee response")?
            .resolved
            .try_into()?;

        resolved_fees.push(resolved_fee);
    }

    Ok(resolved_fees)
}

async fn snapshot_campaign(
    chain_id: i32,
    db: Arc<Db>,
    data_manager_client: Arc<DataManagerClient>,
    campaign: SnapshottableCampaign,
    resolved_reimbursement_fee: U256,
) -> anyhow::Result<Option<DistributeRewardsBundle>> {
    let campaign_id = campaign.id;

    let (snapshot_time, reward_assignments) = if campaign.valid {
        let snapshot_time = campaign
            .updated_at
            .with_context(|| format!("No updated at for campaign with id {}", campaign.id))?;

        let reward_assignments = db
            .get_campaign_reward_assignments(chain_id, campaign.id)
            .in_current_span()
            .await
            .with_context(|| {
                format!("Could not get reward assignments for campaign with id {campaign_id}")
            })?;

        if reward_assignments.is_empty() {
            db.update_snapshot(chain_id, snapshot_time, campaign, vec![], None)
                .in_current_span()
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
        (
            campaign.created_at,
            campaign
                .rewards
                .iter()
                .map(|reward| RewardAssignment {
                    token_address: reward.token_address,
                    account: Address::ZERO,
                    amount: reward.amount,
                })
                .collect::<Vec<RewardAssignment>>(),
        )
    };

    let merkle_tree =
        MerkleTree::from_reward_assignments(&reward_assignments).with_context(|| {
            format!(
                "Could not build Merkle tree from reward assignments for campaign with id {campaign_id}"
            )
        })?;

    let snapshot = Snapshot {
        timestamp: snapshot_time.and_utc().timestamp(),
        leaves: reward_assignments_to_leaves(&reward_assignments),
    };

    let snapshot_data_hash = data_manager_client
        .persist_snapshot(snapshot)
        .in_current_span()
        .await
        .with_context(|| {
            format!("Could not persist snapshot on S3 for campaign with id {campaign_id}")
        })?;

    // TODO: these are currently not used, make them used and find a way to selectively apply
    // reimbursement fees to our various chains
    let mut reimbursement_fees = vec![];
    for assignment in reward_assignments.iter() {
        if assignment.account == Address::ZERO {
            let reimbursement_fee_amount =
                assignment.amount * resolved_reimbursement_fee / U256_1_000_000;

            if !reimbursement_fee_amount.is_zero() {
                reimbursement_fees.push(RewardAmount {
                    token: assignment.token_address,
                    amount: reimbursement_fee_amount,
                });
            }
        }
    }

    let on_chain_update = DistributeRewardsBundle {
        campaignId: campaign.id,
        root: merkle_tree.root(),
        data: snapshot_data_hash,
        // reimbursementFees: reimbursement_fees,
    };

    db.update_snapshot(
        chain_id,
        snapshot_time,
        campaign,
        reward_assignments,
        Some(merkle_tree),
    )
    .in_current_span()
    .await
    .with_context(|| {
        format!("Could not update snapshotted campaign with id {campaign_id} in the database")
    })?;

    Ok(Some(on_chain_update))
}
