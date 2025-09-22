use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    merkle_tree::{MerkleTree, RewardAssignment},
};
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    db::Db,
    types::campaigns::{Reward, SnapshottableCampaign},
};

struct UpdateClaimsParams {
    pub accounts: Vec<Address>,
    pub token_addresses: Vec<Address>,
    pub amounts: Vec<U256>,
}

impl Db {
    pub async fn get_snapshottable_campaigns(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<Vec<SnapshottableCampaign>> {
        // from this query we explicitly exclude points based
        // campaigns since they aren't snapshotted on-chain
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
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
                    JOIN rewards r on c.chain_type = r.chain_type
                        AND c.chain_id = r.chain_id
                        AND c.id = r.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND (
                           (c.valid = TRUE AND c.updated_at IS NOT NULL AND (c.snapshotted_at IS NULL OR c.snapshotted_at < c.to))
                        OR (c.valid = FALSE AND c.snapshotted_at IS NULL)
                    )",
                &[(&chain_type, Type::VARCHAR), (&chain_id, Type::INT4)],
            )
            .in_current_span()
            .await?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id")?;

            let reward = Reward {
                token_address: row.try_get("reward_address")?,
                amount: row.try_get("reward_amount")?,
            };

            let entry = campaigns.entry(id);
            match entry {
                Entry::Vacant(entry) => {
                    entry.insert(SnapshottableCampaign {
                        id,
                        valid: row.try_get("valid")?,
                        to: row.try_get("to")?,
                        created_at: row.try_get("created_at")?,
                        updated_at: row.try_get("updated_at")?,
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
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
    ) -> anyhow::Result<Vec<RewardAssignment>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    token_address,
                    account,
                    amount
                FROM reward_assignments
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                ],
            )
            .in_current_span()
            .await?;

        let mut reward_assignments = vec![];
        for row in rows.into_iter() {
            reward_assignments.push(RewardAssignment {
                token_address: row.try_get("token_address")?,
                account: row.try_get("account")?,
                amount: row.try_get("amount")?,
            })
        }

        Ok(reward_assignments)
    }

    pub async fn update_snapshot(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        snapshot_time: NaiveDateTime,
        updated_campaign: SnapshottableCampaign,
        reward_assignments: Vec<RewardAssignment>,
        merkle_tree: Option<MerkleTree>,
    ) -> anyhow::Result<()> {
        let mut client = self.0.get().in_current_span().await?;
        let transaction = client.transaction().in_current_span().await?;

        for updates in reward_assignments.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = updates.iter().fold(
                UpdateClaimsParams {
                    accounts: vec![],
                    token_addresses: vec![],
                    amounts: vec![],
                },
                |mut acc, update| {
                    acc.token_addresses.push(update.token_address);
                    acc.accounts.push(update.account);
                    acc.amounts.push(update.amount);

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO claims(
                        chain_type,
                        chain_id,
                        campaign_id,
                        token_address,
                        account,
                        amount
                    )
                    SELECT 
                        $1,
                        $2,
                        $3,
                        token_address,
                        account,
                        amount
                    FROM UNNEST(
                        $4::BYTEA[],
                        $5::BYTEA[],
                        $6::NUMERIC[]
                    ) AS t(
                        token_address,
                        account,
                        amount
                    )
                    ON CONFLICT (
                        chain_type,
                        chain_id,
                        campaign_id,
                        token_address,
                        account
                    )
                    DO UPDATE
                    SET amount = EXCLUDED.amount",
                    &[
                        &chain_type,
                        &chain_id,
                        &updated_campaign.id,
                        &params.token_addresses,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .in_current_span()
                .await
                .context("Could not update claims")?;
        }

        if let Some(merkle_tree) = merkle_tree {
            transaction
                .execute(
                    "INSERT INTO merkle_trees (
                        chain_type,
                        chain_id,
                        campaign_id,
                        leaves
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4
                    ) ON CONFLICT (
                        chain_type,
                        chain_id,
                        campaign_id
                    ) DO UPDATE
                    SET leaves = EXCLUDED.leaves",
                    &[
                        &chain_type,
                        &chain_id,
                        &updated_campaign.id,
                        &merkle_tree.nodes,
                    ],
                )
                .in_current_span()
                .await
                .context("Could not update Merkle trees")?;
        }

        transaction
            .execute(
                "UPDATE campaigns SET snapshotted_at = $1 WHERE chain_type = $2 AND chain_id = $3 AND id = $4",
                &[&snapshot_time, &chain_type, &chain_id, &updated_campaign.id],
            )
            .in_current_span()
            .await
            .context("Could not update campaigns")?;

        if updated_campaign
            .updated_at
            .is_some_and(|updated_at| updated_at == updated_campaign.to)
        {
            // the campaign was finalized, we can AT LEAST remove the reward
            // assignments, the positions, and the additional whitelists/blacklists

            transaction
                .execute(
                    "DELETE FROM reward_assignments WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
                .in_current_span()
                .await
                .with_context(|| format!("Could not delete reward assignments on ended campaign with id {}", updated_campaign.id))?;

            transaction
                .execute(
                    "DELETE FROM concentrated_amm_pool_liquidity_positions WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
                .in_current_span()
                .await
                .with_context(|| format!(
                    "Could not delete concentrated AMM pool liquidity positions on ended campaign with id {}",
                    updated_campaign.id
                ))?;

            transaction
                .execute(
                    "DELETE FROM base_weighted_positions WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
                .in_current_span()
                .await
                .with_context(|| format!(
                    "Could not delete base weighted positions on ended campaign with id {}",
                    updated_campaign.id
                ))?;

            transaction
                .execute(
                    "DELETE FROM additional_whitelists WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
                .in_current_span()
                .await
                .with_context(|| format!(
                    "Could not delete additional whitelists on ended campaign with id {}",
                    updated_campaign.id
                ))?;

            transaction
                .execute(
                    "DELETE FROM additional_blacklists WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
                .in_current_span()
                .await
                .with_context(|| format!(
                    "Could not delete additional blacklists on ended campaign with id {}",
                    updated_campaign.id
                ))?;
        }

        transaction.commit().in_current_span().await?;

        Ok(())
    }
}
