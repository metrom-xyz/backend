use anyhow::Context;
use carbon_core::transaction::TransactionMetadata;
use chrono::DateTime;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use metrom_solana_indexer_sdk::utils::{get_instruction_id, native_u64_to_wrapped_u64};

use super::BatchDb;

pub struct RewardsCampaign {
    pub id: [u8; 32],
    pub owner: [u8; 32],
    pub from: u64,
    pub to: u64,
    pub kind: i32,
    pub data: Vec<u8>,
    pub specification_hash: [u8; 32],
    pub token: [u8; 32],
    pub reward_amount: u64,
    pub fee_amount: u64,
}

pub struct PointsCampaign {
    pub id: [u8; 32],
    pub owner: [u8; 32],
    pub from: u64,
    pub to: u64,
    pub kind: i32,
    pub data: Vec<u8>,
    pub specification_hash: [u8; 32],
    pub points: u64,
}

impl BatchDb {
    pub async fn insert_rewards_campaign(
        &self,
        chain_id: i32,
        chain_adapter_client: &ChainAdapterClient,
        metrom_address: Address,
        transaction: &TransactionMetadata,
        instruction_index: u32,
        campaign: RewardsCampaign,
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transaction)
            .await
            .context("Could not insert campaign creation's transaction")?;

        // insert campaign
        self.0
            .execute(
                "INSERT INTO rewards_campaigns(
                    chain_id,
                    id,
                    metrom_address,
                    creation_timestamp,
                    creation_slot,
                    \"owner\",
                    \"from\",
                    \"to\",
                    kind,
                    \"data\",
                    specification_hash,
                    token_address,
                    amount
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
                    &campaign.id.as_ref(),
                    &metrom_address.as_slice(),
                    &DateTime::from_timestamp(transaction.block_time.unwrap(), 0)
                        .unwrap()
                        .naive_utc(),
                    &native_u64_to_wrapped_u64(transaction.slot)?,
                    &campaign.owner.as_ref(),
                    &DateTime::from_timestamp(campaign.from as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &DateTime::from_timestamp(campaign.to as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &campaign.kind,
                    &campaign.data,
                    &campaign.specification_hash.as_ref(),
                    &campaign.token.as_ref(),
                    &native_u64_to_wrapped_u64(campaign.reward_amount)?,
                ],
            )
            .await?;

        let event_id = get_instruction_id(transaction.slot, instruction_index);

        // insert campaign event
        self.0
            .execute(
                "INSERT INTO create_rewards_campaign_events(
                    chain_id,
                    id,
                    transaction_hash,
                    metrom_address,
                    campaign_id,
                    creation_slot,
                    \"owner\",
                    \"from\",
                    \"to\",
                    kind,
                    \"data\",
                    specification_hash,
                    token_address,
                    amount,
                    fee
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
                    $13,
                    $14,
                    $15
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &event_id,
                    &transaction.signature.as_ref(),
                    &metrom_address,
                    &campaign.id.as_ref(),
                    &native_u64_to_wrapped_u64(transaction.slot)?,
                    &campaign.owner.as_ref(),
                    &DateTime::from_timestamp(campaign.from as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &DateTime::from_timestamp(campaign.to as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &campaign.kind,
                    &campaign.data,
                    &campaign.specification_hash.as_ref(),
                    &campaign.token.as_ref(),
                    &native_u64_to_wrapped_u64(campaign.reward_amount)?,
                    &native_u64_to_wrapped_u64(campaign.fee_amount)?,
                ],
            )
            .await?;

        self.ensure_token_exists(chain_adapter_client, chain_id, campaign.token)
            .await
            .context("Could not ensure reward token exists in the database")?;

        Ok(())
    }

    pub async fn insert_points_campaign(
        &self,
        chain_id: i32,
        metrom_address: Address,
        transaction: &TransactionMetadata,
        instruction_index: u32,
        campaign: PointsCampaign,
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transaction)
            .await
            .context("Could not insert campaign creation's transaction")?;

        // insert campaign
        self.0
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
                    &campaign.id.as_ref(),
                    &metrom_address.as_slice(),
                    &DateTime::from_timestamp(transaction.block_time.unwrap(), 0)
                        .unwrap()
                        .naive_utc(),
                    &native_u64_to_wrapped_u64(transaction.slot)?,
                    &campaign.owner.as_ref(),
                    &DateTime::from_timestamp(campaign.from as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &DateTime::from_timestamp(campaign.to as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &campaign.kind,
                    &campaign.data,
                    &campaign.specification_hash.as_ref(),
                    &native_u64_to_wrapped_u64(campaign.points)?,
                ],
            )
            .await?;

        let event_id = get_instruction_id(transaction.slot, instruction_index);

        // insert campaign event
        self.0
            .execute(
                "INSERT INTO create_points_campaign_events(
                    chain_id,
                    id,
                    transaction_hash,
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
                    &event_id,
                    &transaction.signature.as_ref(),
                    &metrom_address,
                    &campaign.id.as_ref(),
                    &native_u64_to_wrapped_u64(transaction.slot)?,
                    &campaign.owner.as_ref(),
                    &DateTime::from_timestamp(campaign.from as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &DateTime::from_timestamp(campaign.to as i64, 0)
                        .unwrap()
                        .naive_utc(),
                    &campaign.kind,
                    &campaign.data,
                    &campaign.specification_hash.as_ref(),
                    &native_u64_to_wrapped_u64(campaign.points)?,
                ],
            )
            .await?;

        Ok(())
    }

    pub async fn update_campaign_owner(
        &self,
        chain_id: i32,
        campaign_id: [u8; 32],
        new_owner: [u8; 32],
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "UPDATE rewards_campaigns SET \"owner\" = $1 WHERE chain_id = $2 AND id = $3",
                &[&new_owner.as_ref(), &chain_id, &campaign_id.as_ref()],
            )
            .await?;

        self.0
            .execute(
                "UPDATE points_campaigns SET \"owner\" = $1 WHERE chain_id = $2 AND id = $3",
                &[&new_owner.as_ref(), &chain_id, &campaign_id.as_ref()],
            )
            .await?;

        Ok(())
    }
}
