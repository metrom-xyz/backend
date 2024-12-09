use std::fmt::Debug;

use alloy::primitives::{Address, FixedBytes, B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{amm::Amm, specification::Specification};
use thiserror::Error;
use tokio_postgres::types::Type;

use super::{Db, ReadDbError};

pub const CAMPAIGNS_CHECKPOINT_ID: i32 = 1;

pub struct IndexedCampaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub dex: String,
    pub amm: Amm,
    pub pool_address: Address,
    pub points: Option<U256>,
    pub valid: bool,
    pub created_at: NaiveDateTime,
}

pub struct IndexedReward {
    pub token_address: Address,
    pub amount: U256,
}

pub struct IndexingBundle {
    pub campaign: IndexedCampaign,
    pub specification: Option<Specification>,
    pub rewards: Vec<IndexedReward>,
}

struct InsertCampaignsParams {
    pub ids: Vec<B256>,
    pub froms: Vec<NaiveDateTime>,
    pub tos: Vec<NaiveDateTime>,
    pub dexes: Vec<String>,
    pub amms: Vec<Amm>,
    pub pool_addresses: Vec<FixedBytes<20>>,
    pub valids: Vec<bool>,
    pub points: Vec<Option<U256>>,
    pub created_ats: Vec<NaiveDateTime>,
}

struct InsertRewardsParams {
    pub campaign_ids: Vec<B256>,
    pub token_addresses: Vec<FixedBytes<20>>,
    pub amounts: Vec<U256>,
}

struct InsertSpecificationsParams {
    pub campaign_ids: Vec<B256>,
    pub bodies: Vec<Specification>,
}

struct AdvanceIndexingParams {
    pub valid_campaigns: usize,
    pub invalid_campaigns: usize,
    pub campaigns: InsertCampaignsParams,
    pub rewards: InsertRewardsParams,
    pub specifications: InsertSpecificationsParams,
}

#[derive(Error, Debug)]
pub enum AdvanceIndexingError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not initiate database transaction")]
    Transaction(#[source] tokio_postgres::Error),
    #[error("Could not fetch data from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not store indexed campaigns into the database")]
    InsertCampaigns(#[source] tokio_postgres::Error),
    #[error("Could not store indexed campaign rewards into the database")]
    InsertRewards(#[source] tokio_postgres::Error),
    #[error("Could not store indexed campaign specifications into the database")]
    InsertSpecifications(#[source] tokio_postgres::Error),
    #[error("Could not update the database checkpoint")]
    UpdateCheckpoint(#[source] tokio_postgres::Error),
    #[error("Could not commit the update transaction to the database")]
    Commit(#[source] tokio_postgres::Error),
}

impl Db {
    pub async fn get_checkpoint_block_number(
        &self,
        chain_id: i32,
    ) -> Result<Option<i64>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT block_number FROM checkpoints WHERE chain_id = $1 AND id = $2",
                &[
                    (&chain_id, Type::INT4),
                    (&CAMPAIGNS_CHECKPOINT_ID, Type::INT4),
                ],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        Ok(if let Some(row) = rows.first() {
            let block_number: i64 = row.try_get("block_number").map_err(ReadDbError::Extract)?;
            Some(block_number)
        } else {
            None
        })
    }

    pub async fn advance_indexing(
        &self,
        chain_id: i32,
        checkpoint_block: i64,
        indexing_bundles: Vec<IndexingBundle>,
    ) -> Result<(usize, usize), AdvanceIndexingError> {
        let params = indexing_bundles.into_iter().fold(
            AdvanceIndexingParams {
                valid_campaigns: 0,
                invalid_campaigns: 0,
                campaigns: InsertCampaignsParams {
                    ids: vec![],
                    froms: vec![],
                    tos: vec![],
                    dexes: vec![],
                    amms: vec![],
                    pool_addresses: vec![],
                    valids: vec![],
                    points: vec![],
                    created_ats: vec![],
                },
                rewards: InsertRewardsParams {
                    campaign_ids: vec![],
                    token_addresses: vec![],
                    amounts: vec![],
                },
                specifications: InsertSpecificationsParams {
                    campaign_ids: vec![],
                    bodies: vec![],
                },
            },
            |mut acc, bundle| {
                if bundle.campaign.valid {
                    acc.valid_campaigns += 1;
                } else {
                    acc.invalid_campaigns += 1;
                }

                acc.campaigns.ids.push(bundle.campaign.id);
                acc.campaigns.froms.push(bundle.campaign.from);
                acc.campaigns.tos.push(bundle.campaign.to);
                acc.campaigns.dexes.push(bundle.campaign.dex);
                acc.campaigns.amms.push(bundle.campaign.amm);
                acc.campaigns
                    .pool_addresses
                    .push(bundle.campaign.pool_address.0);
                acc.campaigns.valids.push(bundle.campaign.valid);
                acc.campaigns.points.push(bundle.campaign.points);
                acc.campaigns.created_ats.push(bundle.campaign.created_at);

                for reward in bundle.rewards.into_iter() {
                    acc.rewards.campaign_ids.push(bundle.campaign.id);
                    acc.rewards.token_addresses.push(reward.token_address.0);
                    acc.rewards.amounts.push(reward.amount);
                }

                if let Some(specification) = bundle.specification {
                    acc.specifications.campaign_ids.push(bundle.campaign.id);
                    acc.specifications.bodies.push(specification);
                }

                acc
            },
        );

        let mut client = self.0.get().await.map_err(AdvanceIndexingError::Connect)?;
        let transaction = client
            .transaction()
            .await
            .map_err(AdvanceIndexingError::Transaction)?;

        transaction
            .execute(
                "INSERT INTO campaigns(
                    chain_id,
                    id,
                    \"from\",
                    \"to\",
                    dex,
                    amm,
                    pool_address,
                    valid,
                    points,
                    created_at
                )
                SELECT 
                    $1,
                    id,
                    \"from\",
                    \"to\",
                    dex,
                    amm,
                    pool_address,
                    valid,
                    points,
                    created_at
                FROM UNNEST(
                    $2::BYTEA[],
                    $3::TIMESTAMP[],
                    $4::TIMESTAMP[],
                    $5::VARCHAR[],
                    $6::VARCHAR[],
                    $7::BYTEA[],
                    $8::BOOLEAN[],
                    $9::NUMERIC[],
                    $10::TIMESTAMP[]
                ) AS t(
                    id,
                    \"from\",
                    \"to\",
                    dex,
                    amm,
                    pool_address,
                    valid,
                    points,
                    created_at
                )",
                &[
                    &chain_id,
                    &params.campaigns.ids,
                    &params.campaigns.froms,
                    &params.campaigns.tos,
                    &params.campaigns.dexes,
                    &params.campaigns.amms,
                    &params.campaigns.pool_addresses,
                    &params.campaigns.valids,
                    &params.campaigns.points,
                    &params.campaigns.created_ats,
                ],
            )
            .await
            .map_err(AdvanceIndexingError::InsertCampaigns)?;

        transaction
            .execute(
                "INSERT INTO rewards(
                    chain_id,
                    campaign_id,
                    token_address,
                    amount
                )
                SELECT 
                    $1,
                    campaign_id,
                    token_address,
                    amount
                FROM UNNEST(
                    $2::BYTEA[],
                    $3::BYTEA[],
                    $4::NUMERIC[]
                ) AS t(
                    campaign_id,
                    token_address,
                    amount
                )",
                &[
                    &chain_id,
                    &params.rewards.campaign_ids,
                    &params.rewards.token_addresses,
                    &params.rewards.amounts,
                ],
            )
            .await
            .map_err(AdvanceIndexingError::InsertRewards)?;

        transaction
            .execute(
                "INSERT INTO specifications(
                    chain_id,
                    campaign_id,
                    body
                )
                SELECT
                    $1,
                    campaign_id,
                    body
                FROM UNNEST(
                    $2::BYTEA[],
                    $3::JSONB[]
                ) AS t(
                    campaign_id,
                    body
                )",
                &[
                    &chain_id,
                    &params.specifications.campaign_ids,
                    &params.specifications.bodies,
                ],
            )
            .await
            .map_err(AdvanceIndexingError::InsertSpecifications)?;

        transaction
            .execute(
                "INSERT INTO checkpoints (chain_id, id, block_number)
                VALUES ($1, $2, $3)
                ON CONFLICT (chain_id, id)
                DO UPDATE
                SET block_number = EXCLUDED.block_number",
                &[&chain_id, &CAMPAIGNS_CHECKPOINT_ID, &checkpoint_block],
            )
            .await
            .map_err(AdvanceIndexingError::UpdateCheckpoint)?;

        transaction
            .commit()
            .await
            .map_err(AdvanceIndexingError::Commit)?;

        Ok((params.valid_campaigns, params.invalid_campaigns))
    }
}
