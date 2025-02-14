use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, FixedBytes, B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::merkle_tree::{MerkleTree, RewardAssignment};
use thiserror::Error;
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    db::{Db, ReadDbError},
    types::campaigns::{Reward, SnapshottableCampaign},
};

struct UpdateClaimsParams {
    pub accounts: Vec<FixedBytes<20>>,
    pub token_addresses: Vec<FixedBytes<20>>,
    pub amounts: Vec<U256>,
}

#[derive(Error, Debug)]
pub enum UpdateSnapshotError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not initiate database transaction")]
    Transaction(#[source] tokio_postgres::Error),
    #[error("Could not update claims into the database")]
    UpdateClaims(#[source] tokio_postgres::Error),
    #[error("Could not update Merkle tree into the database")]
    UpdateMerkleTree(#[source] tokio_postgres::Error),
    #[error("Could not update the campaign into the database")]
    UpdateCampaign(#[source] tokio_postgres::Error),
    #[error("Could not delete the reward assignments from the database")]
    DeleteRewardAssignments(#[source] tokio_postgres::Error),
    #[error("Could not commit the update transaction to the database")]
    Commit(#[source] tokio_postgres::Error),
}

impl Db {
    pub async fn get_snapshottable_campaigns(
        &self,
        chain_id: i32,
    ) -> Result<Vec<SnapshottableCampaign>, ReadDbError> {
        // from this query we explicitly exclude points based
        // campaigns since they aren't snapshotted on-chain
        let rows = self
            .0
            .get()
            .in_current_span().await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT 
                    c.id,
                    c.valid,
                    c.to,
                    c.updated_at,
                    c.created_at,
                    r.token_address AS reward_address,
                    r.amount AS reward_amount
                FROM campaigns c
                    JOIN rewards r on c.chain_id = r.chain_id
                        AND c.id = r.campaign_id
                WHERE c.chain_id = $1
                    AND (
                           (c.valid = TRUE AND c.updated_at IS NOT NULL AND (c.snapshotted_at IS NULL OR c.snapshotted_at < c.to))
                        OR (c.valid = FALSE AND c.snapshotted_at IS NULL)
                    )",
                &[(&chain_id, Type::INT4)],
            )
            .in_current_span().await
            .map_err(ReadDbError::Fetch)?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id").map_err(ReadDbError::Extract)?;

            let reward = Reward {
                token_address: Address(
                    row.try_get("reward_address")
                        .map_err(ReadDbError::Extract)?,
                ),
                amount: row.try_get("reward_amount").map_err(ReadDbError::Extract)?,
            };

            let entry = campaigns.entry(id);
            match entry {
                Entry::Vacant(entry) => {
                    entry.insert(SnapshottableCampaign {
                        id,
                        valid: row.try_get("valid").map_err(ReadDbError::Extract)?,
                        to: row.try_get("to").map_err(ReadDbError::Extract)?,
                        created_at: row.try_get("created_at").map_err(ReadDbError::Extract)?,
                        updated_at: row.try_get("updated_at").map_err(ReadDbError::Extract)?,
                        rewards: vec![reward],
                    });
                }
                Entry::Occupied(entry) => {
                    entry.into_mut().rewards.push(reward);
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn get_campaign_reward_assignments(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<RewardAssignment>, ReadDbError> {
        let rows = self
            .0
            .get()
            .in_current_span().await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT token_address, account, amount FROM reward_assignments WHERE chain_id = $1 AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .in_current_span().await
            .map_err(ReadDbError::Fetch)?;

        let mut reward_assignments = vec![];
        for row in rows.into_iter() {
            reward_assignments.push(RewardAssignment {
                token_address: Address(row.try_get("token_address").map_err(ReadDbError::Extract)?),
                account: Address(row.try_get("account").map_err(ReadDbError::Extract)?),
                amount: row.try_get("amount").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(reward_assignments)
    }

    pub async fn update_snapshot(
        &self,
        chain_id: i32,
        snapshot_time: NaiveDateTime,
        updated_campaign: SnapshottableCampaign,
        reward_assignments: Vec<RewardAssignment>,
        merkle_tree: Option<MerkleTree>,
    ) -> Result<(), UpdateSnapshotError> {
        let mut client = self
            .0
            .get()
            .in_current_span()
            .await
            .map_err(UpdateSnapshotError::Connect)?;
        let transaction = client
            .transaction()
            .in_current_span()
            .await
            .map_err(UpdateSnapshotError::Transaction)?;

        for updates in reward_assignments.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = updates.iter().fold(
                UpdateClaimsParams {
                    accounts: vec![],
                    token_addresses: vec![],
                    amounts: vec![],
                },
                |mut acc, update| {
                    acc.token_addresses.push(update.token_address.0);
                    acc.accounts.push(update.account.0);
                    acc.amounts.push(update.amount);

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO claims(
                        chain_id,
                        campaign_id,
                        token_address,
                        account,
                        amount
                    )
                    SELECT 
                        $1,
                        $2,
                        token_address,
                        account,
                        amount
                    FROM UNNEST(
                        $3::BYTEA[],
                        $4::BYTEA[],
                        $5::NUMERIC[]
                    ) AS t(
                        token_address,
                        account,
                        amount
                    )
                    ON CONFLICT (
                        chain_id,
                        campaign_id,
                        token_address,
                        account
                    )
                    DO UPDATE
                    SET amount = EXCLUDED.amount",
                    &[
                        &chain_id,
                        &updated_campaign.id,
                        &params.token_addresses,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .in_current_span()
                .await
                .map_err(UpdateSnapshotError::UpdateClaims)?;
        }

        if let Some(merkle_tree) = merkle_tree {
            transaction
                .execute(
                    "INSERT INTO merkle_trees (
                        chain_id,
                        campaign_id,
                        leaves
                    ) VALUES (
                        $1,
                        $2,
                        $3
                    ) ON CONFLICT (
                        chain_id,
                        campaign_id
                    ) DO UPDATE
                    SET leaves = EXCLUDED.leaves",
                    &[&chain_id, &updated_campaign.id, &merkle_tree],
                )
                .in_current_span()
                .await
                .map_err(UpdateSnapshotError::UpdateMerkleTree)?;
        }

        transaction
            .execute(
                "UPDATE campaigns SET snapshotted_at = $1 WHERE chain_id = $2 AND id = $3",
                &[&snapshot_time, &chain_id, &updated_campaign.id],
            )
            .in_current_span()
            .await
            .map_err(UpdateSnapshotError::UpdateCampaign)?;

        if updated_campaign
            .updated_at
            .is_some_and(|updated_at| updated_at == updated_campaign.to)
        {
            // the campaign was finalized, we can AT LEAST remove the reward
            // assignments

            transaction
                .execute(
                    "DELETE FROM reward_assignments WHERE chain_id = $1 AND campaign_id = $2",
                    &[&chain_id, &updated_campaign.id],
                )
                .in_current_span()
                .await
                .map_err(UpdateSnapshotError::DeleteRewardAssignments)?;
        }

        transaction
            .commit()
            .in_current_span()
            .await
            .map_err(UpdateSnapshotError::Commit)?;

        Ok(())
    }
}
