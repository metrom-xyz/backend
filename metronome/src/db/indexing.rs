use std::{collections::HashSet, fmt::Debug};

use alloy::primitives::{Address, FixedBytes, B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{amm::Amm, specification::Specification};
use thiserror::Error;
use tokio_postgres::types::Type;

use crate::subgraph::IndexedSubgraphCampaignDistributables;

use super::{Db, ReadDbError};

pub const CAMPAIGNS_CHECKPOINT_ID: i32 = 1;

pub struct IndexedCampaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub valid: bool,
    pub created_at: NaiveDateTime,
}

pub struct IndexedAmmPool {
    pub address: Address,
    pub dex: String,
    pub amm: Amm,
}

pub struct IndexedLiquityV2Target {
    pub brand: String,
    pub collaterals: HashSet<Address>,
}

pub enum IndexedTarget {
    AmmPoolLiquidity(IndexedAmmPool),
    LiquityV2Debt(IndexedLiquityV2Target),
    LiquityV2Collateral(IndexedLiquityV2Target),
}

pub struct IndexedReward {
    pub token_address: Address,
    pub amount: U256,
}

pub enum IndexedDistributables {
    Rewards(Vec<IndexedReward>),
    Points(U256),
}

impl From<IndexedSubgraphCampaignDistributables> for IndexedDistributables {
    fn from(value: IndexedSubgraphCampaignDistributables) -> Self {
        match value {
            IndexedSubgraphCampaignDistributables::Rewards(rewards) => Self::Rewards(
                rewards
                    .into_iter()
                    .map(|reward| IndexedReward {
                        token_address: reward.token,
                        amount: reward.amount,
                    })
                    .collect(),
            ),
            IndexedSubgraphCampaignDistributables::Points(points) => Self::Points(points),
        }
    }
}

pub struct IndexingBundle {
    pub campaign: IndexedCampaign,
    pub target: Option<IndexedTarget>, // None if the campaign is invalid
    pub specification: Option<Specification>,
    pub distributables: IndexedDistributables,
}

struct InsertCampaignsParams {
    pub ids: Vec<B256>,
    pub froms: Vec<NaiveDateTime>,
    pub tos: Vec<NaiveDateTime>,
    pub valids: Vec<bool>,
    pub created_ats: Vec<NaiveDateTime>,
}

struct InsertAmmPoolsParams {
    pub campaign_ids: Vec<B256>,
    pub addresses: Vec<FixedBytes<20>>,
    pub dexes: Vec<String>,
    pub amms: Vec<Amm>,
}

struct InsertLiquityV2TargetsParams {
    pub campaign_id: B256,
    pub brand: String,
    pub collaterals: Vec<FixedBytes<20>>,
}

struct InsertRewardsParams {
    pub campaign_ids: Vec<B256>,
    pub token_addresses: Vec<FixedBytes<20>>,
    pub amounts: Vec<U256>,
}

struct InsertPointsParams {
    pub campaign_ids: Vec<B256>,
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
    pub amm_pools: InsertAmmPoolsParams,
    pub liquity_v2_debt_targets: Vec<InsertLiquityV2TargetsParams>,
    pub liquity_v2_collateral_targets: Vec<InsertLiquityV2TargetsParams>,
    pub rewards: InsertRewardsParams,
    pub points: InsertPointsParams,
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
    #[error("Could not store indexed campaigns AMM pools into the database")]
    InsertAmmPools(#[source] tokio_postgres::Error),
    #[error("Could not store indexed campaigns Liquity V2 debt targets into the database")]
    InsertLiquityV2DebtTargets(#[source] tokio_postgres::Error),
    #[error("Could not store indexed campaigns Liquity V2 collateral targets into the database")]
    InsertLiquityV2CollateralTargets(#[source] tokio_postgres::Error),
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
                    valids: vec![],
                    created_ats: vec![],
                },
                amm_pools: InsertAmmPoolsParams {
                    campaign_ids: vec![],
                    addresses: vec![],
                    dexes: vec![],
                    amms: vec![],
                },
                liquity_v2_debt_targets: vec![],
                liquity_v2_collateral_targets: vec![],
                rewards: InsertRewardsParams {
                    campaign_ids: vec![],
                    token_addresses: vec![],
                    amounts: vec![],
                },
                points: InsertPointsParams {
                    campaign_ids: vec![],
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
                acc.campaigns.valids.push(bundle.campaign.valid);
                acc.campaigns.created_ats.push(bundle.campaign.created_at);

                if let Some(target) = bundle.target {
                    match target {
                        IndexedTarget::AmmPoolLiquidity(pool) => {
                            acc.amm_pools.campaign_ids.push(bundle.campaign.id);
                            acc.amm_pools.addresses.push(pool.address.0);
                            acc.amm_pools.dexes.push(pool.dex);
                            acc.amm_pools.amms.push(pool.amm);
                        }
                        IndexedTarget::LiquityV2Debt(target) => {
                            acc.liquity_v2_debt_targets
                                .push(InsertLiquityV2TargetsParams {
                                    campaign_id: bundle.campaign.id,
                                    brand: target.brand,
                                    collaterals: target
                                        .collaterals
                                        .into_iter()
                                        .map(|address| address.0)
                                        .collect(),
                                });
                        }
                        IndexedTarget::LiquityV2Collateral(target) => {
                            acc.liquity_v2_collateral_targets
                                .push(InsertLiquityV2TargetsParams {
                                    campaign_id: bundle.campaign.id,
                                    brand: target.brand,
                                    collaterals: target
                                        .collaterals
                                        .into_iter()
                                        .map(|address| address.0)
                                        .collect(),
                                });
                        }
                    }
                }

                match bundle.distributables {
                    IndexedDistributables::Rewards(rewards) => {
                        for reward in rewards.into_iter() {
                            acc.rewards.campaign_ids.push(bundle.campaign.id);
                            acc.rewards.token_addresses.push(reward.token_address.0);
                            acc.rewards.amounts.push(reward.amount);
                        }
                    }
                    IndexedDistributables::Points(points) => {
                        acc.points.campaign_ids.push(bundle.campaign.id);
                        acc.points.amounts.push(points);
                    }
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

        if !params.campaigns.ids.is_empty() {
            transaction
                .execute(
                    "INSERT INTO campaigns(
                        chain_id,
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at
                    )
                    SELECT 
                        $1,
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at
                    FROM UNNEST(
                        $2::BYTEA[],
                        $3::TIMESTAMP[],
                        $4::TIMESTAMP[],
                        $5::BOOLEAN[],
                        $6::TIMESTAMP[]
                    ) AS t(
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at
                    )",
                    &[
                        &chain_id,
                        &params.campaigns.ids,
                        &params.campaigns.froms,
                        &params.campaigns.tos,
                        &params.campaigns.valids,
                        &params.campaigns.created_ats,
                    ],
                )
                .await
                .map_err(AdvanceIndexingError::InsertCampaigns)?;

            if !params.amm_pools.campaign_ids.is_empty() {
                transaction
                    .execute(
                        "INSERT INTO amm_pools(
                            chain_id,
                            campaign_id,
                            address,
                            dex,
                            amm
                        )
                        SELECT 
                            $1,
                            campaign_id,
                            address,
                            dex,
                            amm
                        FROM UNNEST(
                            $2::BYTEA[],
                            $3::BYTEA[],
                            $4::VARCHAR[],
                            $5::VARCHAR[]
                        ) AS t(
                            campaign_id,
                            address,
                            dex,
                            amm
                        )",
                        &[
                            &chain_id,
                            &params.amm_pools.campaign_ids,
                            &params.amm_pools.addresses,
                            &params.amm_pools.dexes,
                            &params.amm_pools.amms,
                        ],
                    )
                    .await
                    .map_err(AdvanceIndexingError::InsertAmmPools)?;
            }

            for target in params.liquity_v2_debt_targets.into_iter() {
                transaction
                    .execute(
                        "INSERT INTO liquity_v2_debt_targets(chain_id, campaign_id, brand, collaterals) VALUES ($1, $2, $3, $4)",
                        &[&chain_id, &target.campaign_id, &target.brand, &target.collaterals],
                    )
                    .await
                    .map_err(AdvanceIndexingError::InsertLiquityV2DebtTargets)?;
            }

            for target in params.liquity_v2_collateral_targets.into_iter() {
                transaction
                    .execute(
                        "INSERT INTO liquity_v2_collateral_targets(chain_id, campaign_id, brand, collaterals) VALUES ($1, $2, $3, $4)",
                        &[&chain_id, &target.campaign_id, &target.brand, &target.collaterals],
                    )
                    .await
                    .map_err(AdvanceIndexingError::InsertLiquityV2CollateralTargets)?;
            }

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
                    "INSERT INTO points(chain_id, campaign_id, amount)
                    SELECT $1, campaign_id, amount
                    FROM UNNEST($2::BYTEA[], $3::NUMERIC[]) AS t(campaign_id, amount)",
                    &[
                        &chain_id,
                        &params.points.campaign_ids,
                        &params.points.amounts,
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
        }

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
