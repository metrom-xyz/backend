use alloy::primitives::{B256, U64};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::db::{get_event_id, native_u64_to_wrapped_u64};

use super::Db;

pub struct Reward {
    pub token: Address,
    pub amount: U64,
    pub fee: U64,
}

pub struct RewardsCampaign<'a> {
    pub id: B256,
    pub creation_timestamp: NaiveDateTime,
    pub creation_block_number: u64,
    pub owner: Address,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub kind: i32,
    pub data: &'a [u8],
    pub specification_hash: Option<B256>,
    pub rewards: Vec<Reward>,
}

pub struct PointsCampaign<'a> {
    pub id: B256,
    pub creation_timestamp: NaiveDateTime,
    pub creation_block_number: u64,
    pub owner: Address,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub kind: i32,
    pub data: &'a [u8],
    pub specification_hash: Option<B256>,
    pub points: U64,
}

impl Db {
    pub async fn insert_rewards_campaign<'a>(
        &self,
        metrom_address: Address,
        version: u64,
        event_index: usize,
        campaign: RewardsCampaign<'a>,
    ) -> anyhow::Result<()> {
        self.insert_transaction(version, campaign.creation_block_number)
            .await
            .context("Could not insert campaign creation's transaction")?;

        let creation_block_number = native_u64_to_wrapped_u64(campaign.creation_block_number)?;

        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;

        // insert campaign
        transaction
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
                    &self.chain_id,
                    &campaign.id,
                    &metrom_address.as_slice(),
                    &campaign.creation_timestamp,
                    &creation_block_number,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data,
                    &campaign.specification_hash,
                ],
            )
            .in_current_span()
            .await?;

        let event_id = get_event_id(version, event_index);

        // insert campaign event
        transaction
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
                    &self.chain_id,
                    &event_id,
                    &native_u64_to_wrapped_u64(version)?,
                    &metrom_address,
                    &campaign.id,
                    &creation_block_number,
                    &campaign.owner,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data,
                    &campaign.specification_hash,
                ],
            )
            .in_current_span()
            .await?;

        self.ensure_tokens_exist(campaign.rewards.iter().map(|reward| reward.token).collect())
            .await
            .context("Could not ensure reward tokens existed in the database")?;

        for reward in campaign.rewards {
            let reward_id: Vec<u8> = [
                campaign.id,
                reward
                    .token
                    .as_b256()
                    .context("Could not represent reward token address as a B256")?
                    .0,
            ]
            .concat();

            // insert reward
            transaction
                .execute(
                    "INSERT INTO rewards(
                        chain_id,
                        id,
                        campaign_id,
                        token,
                        amount
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4,
                        $5
                    ) ON CONFLICT DO NOTHING",
                    &[
                        &self.chain_id,
                        &reward_id,
                        &campaign.id,
                        &reward.token,
                        &reward.amount,
                    ],
                )
                .in_current_span()
                .await?;

            // insert reward for event
            transaction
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
                        &self.chain_id,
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

    pub async fn insert_points_campaign<'a>(
        &self,
        metrom_address: Address,
        version: u64,
        event_index: usize,
        campaign: PointsCampaign<'a>,
    ) -> anyhow::Result<()> {
        self.insert_transaction(version, campaign.creation_block_number)
            .await
            .context("Could not insert campaign creation's transaction")?;

        let creation_block_number: U64 = native_u64_to_wrapped_u64(campaign.creation_block_number)?;

        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;

        // insert campaign
        transaction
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
                    &self.chain_id,
                    &campaign.id,
                    &metrom_address.as_slice(),
                    &campaign.creation_timestamp,
                    &creation_block_number,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data,
                    &campaign.specification_hash,
                    &campaign.points,
                ],
            )
            .in_current_span()
            .await?;

        // insert campaign event
        transaction
            .execute(
                "INSERT INTO create_points_campaigns_events(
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
                    &self.chain_id,
                    &get_event_id(version, event_index),
                    &native_u64_to_wrapped_u64(version)?,
                    &metrom_address.as_slice(),
                    &campaign.id,
                    &creation_block_number,
                    &campaign.owner,
                    &campaign.from,
                    &campaign.to,
                    &campaign.kind,
                    &campaign.data,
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
        campaign_id: B256,
        new_owner: Address,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "UPDATE rewards_campaigns SET \"owner\" = $1 WHERE chain_id = $2 AND id = $3",
                &[&new_owner, &self.chain_id, &campaign_id],
            )
            .in_current_span()
            .await?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "UPDATE points_campaigns SET \"owner\" = $1 WHERE chain_id = $2 AND id = $3",
                &[&new_owner, &self.chain_id, &campaign_id],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
