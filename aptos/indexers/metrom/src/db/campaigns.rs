use std::sync::Arc;

use alloy::primitives::{B256, Bytes, U64};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_aptos_indexer_sdk::{
    types::ProcessableTransaction,
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use super::Db;

pub struct Reward {
    pub token: Address,
    pub amount: U64,
    pub fee: U64,
}

pub struct RewardsCampaign {
    pub id: B256,
    pub creation_timestamp: NaiveDateTime,
    pub creation_block_number: u64,
    pub owner: Address,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub kind: i32,
    pub data: Bytes,
    pub specification_hash: Option<B256>,
    pub rewards: Vec<Reward>,
}

pub struct PointsCampaign {
    pub id: B256,
    pub creation_timestamp: NaiveDateTime,
    pub creation_block_number: u64,
    pub owner: Address,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub kind: i32,
    pub data: Bytes,
    pub specification_hash: Option<B256>,
    pub points: U64,
}

impl Db {
    pub async fn insert_rewards_campaign(
        &self,
        chain_id: i32,
        chain_adapter_client: Arc<ChainAdapterClient>,
        metrom_address: Address,
        transaction: &ProcessableTransaction,
        event_index: usize,
        campaign: RewardsCampaign,
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transaction)
            .in_current_span()
            .await
            .context("Could not insert campaign creation's transaction")?;

        let creation_block_number = native_u64_to_wrapped_u64(campaign.creation_block_number)?;

        // insert campaign
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO rewards_campaigns(
                    chain_id,
                    id,
                    metrom_address,
                    creation_timestamp,
                    creation_block_number,
                    \"from\",
                    \"to\",
                    kind,
                    \"data\",
                    specification_hash
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    $9,
                    $10
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &campaign.id,
                    &metrom_address.as_slice(),
                    &campaign.creation_timestamp,
                    &creation_block_number,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data.0.to_vec(),
                    &campaign.specification_hash,
                ],
            )
            .in_current_span()
            .await?;

        let event_id = get_event_id(transaction, event_index);

        // insert campaign event
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO create_rewards_campaign_events(
                    chain_id,
                    id,
                    transaction_version,
                    metrom_address,
                    campaign_id,
                    creation_block_number,
                    \"owner\",
                    \"from\",
                    \"to\",
                    kind,
                    \"data\",
                    specification_hash
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    $9,
                    $10,
                    $11,
                    $12
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &event_id,
                    &native_u64_to_wrapped_u64(transaction.version)?,
                    &metrom_address,
                    &campaign.id,
                    &creation_block_number,
                    &campaign.owner,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data.0.to_vec(),
                    &campaign.specification_hash,
                ],
            )
            .in_current_span()
            .await?;

        self.ensure_tokens_exist(
            chain_adapter_client,
            chain_id,
            campaign.rewards.iter().map(|reward| reward.token).collect(),
        )
        .in_current_span()
        .await
        .context("Could not ensure reward tokens existed in the database")?;

        for reward in campaign.rewards {
            // insert reward
            self.pool
                .get()
                .in_current_span()
                .await?
                .execute(
                    "INSERT INTO rewards(
                        chain_id,
                        campaign_id,
                        token_address,
                        amount
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4
                    ) ON CONFLICT DO NOTHING",
                    &[&chain_id, &campaign.id, &reward.token, &reward.amount],
                )
                .in_current_span()
                .await?;

            // insert reward for event
            self.pool
                .get()
                .in_current_span()
                .await?
                .execute(
                    "INSERT INTO created_campaigns_rewards(
                        chain_id,
                        event_id,
                        token_address,
                        amount,
                        fee
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4,
                        $5
                    ) ON CONFLICT DO NOTHING",
                    &[
                        &chain_id,
                        &event_id,
                        &reward.token,
                        &reward.amount,
                        &reward.fee,
                    ],
                )
                .in_current_span()
                .await?;
        }

        Ok(())
    }

    pub async fn insert_points_campaign(
        &self,
        chain_id: i32,
        metrom_address: Address,
        transaction: &ProcessableTransaction,
        event_index: usize,
        campaign: PointsCampaign,
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transaction)
            .in_current_span()
            .await
            .context("Could not insert campaign creation's transaction")?;

        let creation_block_number: U64 = native_u64_to_wrapped_u64(campaign.creation_block_number)?;

        // insert campaign
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO points_campaigns(
                    chain_id,
                    id,
                    metrom_address,
                    creation_timestamp,
                    creation_block_number,
                    \"owner\",
                    \"from\",
                    \"to\",
                    kind,
                    \"data\",
                    specification_hash,
                    points
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    $9,
                    $10,
                    $11,
                    $12
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &campaign.id,
                    &metrom_address.as_slice(),
                    &campaign.creation_timestamp,
                    &creation_block_number,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data.0.to_vec(),
                    &campaign.specification_hash,
                    &campaign.points,
                ],
            )
            .in_current_span()
            .in_current_span()
            .await?;

        // insert campaign event
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO create_points_campaign_events(
                    chain_id,
                    id,
                    transaction_version,
                    metrom_address,
                    campaign_id,
                    creation_block_number,
                    \"owner\",
                    \"from\",
                    \"to\",
                    kind,
                    \"data\",
                    specification_hash,
                    points
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    $9,
                    $10,
                    $11,
                    $12,
                    $13
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &get_event_id(transaction, event_index),
                    &native_u64_to_wrapped_u64(transaction.version)?,
                    &metrom_address.as_slice(),
                    &campaign.id,
                    &creation_block_number,
                    &campaign.owner,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data.0.to_vec(),
                    &campaign.specification_hash,
                    &campaign.points,
                ],
            )
            .in_current_span()
            .await?;

        Ok(())
    }

    pub async fn update_campaign_owner(
        &self,
        chain_id: i32,
        campaign_id: B256,
        new_owner: Address,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "UPDATE rewards_campaigns SET \"owner\" = $1 WHERE chain_id = $2 AND id = $3",
                &[&new_owner, &chain_id, &campaign_id],
            )
            .in_current_span()
            .await?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "UPDATE points_campaigns SET \"owner\" = $1 WHERE chain_id = $2 AND id = $3",
                &[&new_owner, &chain_id, &campaign_id],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
