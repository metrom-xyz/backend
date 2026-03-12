use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    distributable::Distributable,
    merkle_tree::{MerkleTree, RewardAssignment},
};
use tokio_postgres::types::Type;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE, db::Db, types::campaigns::SnapshottableCampaign,
};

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
            .await?
            .query_typed(
                "SELECT 
                    c.id,
                    c.valid,
                    c.to,
                    c.updated_at,
                    c.created_at,
                    d.asset AS distributable_asset,
                    d.amount AS distributable_amount,
                    d.remaining AS distributable_remaining
                FROM campaigns c
                    JOIN distributables d on c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND d.asset != '\\x0000000000000000000000000000000000000000'
                    AND (
                           (c.valid = TRUE AND c.updated_at IS NOT NULL AND (c.snapshotted_at IS NULL OR c.snapshotted_at < c.to))
                        OR (c.valid = FALSE AND c.snapshotted_at IS NULL)
                    )",
                &[(&chain_type, Type::VARCHAR), (&chain_id, Type::INT4)],
            )
            .await?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id")?;

            let distributable = Distributable {
                asset: row.try_get("distributable_asset")?,
                amount: row.try_get("distributable_amount")?,
                remaining: row.try_get("distributable_remaining")?,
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
                        distributables: vec![distributable],
                    });
                }
                Entry::Occupied(entry) => {
                    entry.into_mut().distributables.push(distributable);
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
            .await?
            .query_typed(
                "SELECT asset, account, amount
                FROM assignments
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3
                    AND asset IS NOT NULL",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                ],
            )
            .await?;

        let mut assignments = vec![];
        for row in rows.into_iter() {
            assignments.push(RewardAssignment {
                asset: row.try_get("asset")?,
                account: row.try_get("account")?,
                amount: row.try_get("amount")?,
            })
        }

        Ok(assignments)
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
        let mut client = self.0.get().await?;
        let transaction = client.transaction().await?;

        struct UpdateClaimsParams {
            pub assets: Vec<Address>,
            pub accounts: Vec<Address>,
            pub amounts: Vec<U256>,
        }

        for chunk in reward_assignments.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let mut params = UpdateClaimsParams {
                assets: vec![],
                accounts: vec![],
                amounts: vec![],
            };

            for assignment in chunk.iter() {
                params.assets.push(assignment.asset);
                params.accounts.push(assignment.account);
                params.amounts.push(assignment.amount);
            }

            transaction
                .execute(
                    "INSERT INTO claims(chain_type, chain_id, campaign_id, asset, account, amount)
                    SELECT $1, $2, $3, asset, account, amount
                    FROM UNNEST($4::BYTEA[], $5::BYTEA[], $6::NUMERIC[])
                    AS t(asset, account, amount)
                    ON CONFLICT (chain_type, chain_id, campaign_id, asset,account)
                    DO UPDATE
                    SET amount = EXCLUDED.amount",
                    &[
                        &chain_type,
                        &chain_id,
                        &updated_campaign.id,
                        &params.assets,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .await
                .with_context(|| {
                    format!(
                        "Could not update claims for campaign with id {}",
                        updated_campaign.id
                    )
                })?;
        }

        if let Some(merkle_tree) = merkle_tree {
            transaction
                .execute(
                    "INSERT INTO merkle_trees (chain_type, chain_id, campaign_id, leaves)
                    VALUES ($1, $2, $3, $4)
                    ON CONFLICT (chain_type, chain_id, campaign_id)
                    DO UPDATE
                    SET leaves = EXCLUDED.leaves",
                    &[
                        &chain_type,
                        &chain_id,
                        &updated_campaign.id,
                        &merkle_tree.nodes,
                    ],
                )
                .await
                .with_context(|| {
                    format!(
                        "Could not update Merkle trees for campaign with id {}",
                        updated_campaign.id
                    )
                })?;
        }

        transaction
            .execute(
                "UPDATE campaigns SET snapshotted_at = $1 WHERE chain_type = $2 AND chain_id = $3 AND id = $4",
                &[&snapshot_time, &chain_type, &chain_id, &updated_campaign.id],
            )
            .await
            .with_context(|| {
                    format!(
                        "Could not update campaign with id {}",
                        updated_campaign.id
                    )
                })?;

        if updated_campaign
            .updated_at
            .is_some_and(|updated_at| updated_at == updated_campaign.to)
        {
            // the campaign was finalized, we can AT LEAST remove the assignments, the positions,
            // and the additional whitelists/blacklists

            transaction
                .execute(
                    "DELETE FROM assignments WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
                .await
                .with_context(|| format!("Could not delete assignments on ended campaign with id {}", updated_campaign.id))?;

            transaction
                .execute(
                    "DELETE FROM concentrated_amm_pool_liquidity_positions WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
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
                .await
                .with_context(|| format!(
                    "Could not delete base weighted positions on ended campaign with id {}",
                    updated_campaign.id
                ))?;

            transaction
                .execute(
                    "DELETE FROM bridged_weighted_positions WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
                .await
                .with_context(|| format!(
                    "Could not delete bridged weighted positions on ended campaign with id {}",
                    updated_campaign.id
                ))?;

            transaction
                .execute(
                    "DELETE FROM additional_whitelists WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                    &[&chain_type, &chain_id, &updated_campaign.id],
                )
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
                .await
                .with_context(|| format!(
                    "Could not delete additional blacklists on ended campaign with id {}",
                    updated_campaign.id
                ))?;
        }

        transaction.commit().await?;

        Ok(())
    }
}
