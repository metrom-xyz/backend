use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, campaign_target::CampaignTarget, chain_type::ChainType,
    distributable::Distributable, specification::Specification,
};
use tokio_postgres::types::Type;

use crate::constants::CAMPAIGNS_CHECKPOINT_ID;

use super::Db;

pub struct IndexedCampaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub valid: bool,
    pub created_at: NaiveDateTime,
    pub points: bool,
}

pub struct IndexingBundle {
    pub campaign: IndexedCampaign,
    pub target: Option<CampaignTarget>, // None if the campaign is invalid
    pub specification: Option<Specification>,
    pub distributables: Vec<Distributable>,
}

impl Db {
    pub async fn get_checkpoint_block_number(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<Option<i64>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT block_number FROM checkpoints WHERE chain_type = $1 AND chain_id = $2 AND id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&CAMPAIGNS_CHECKPOINT_ID, Type::INT4),
                ],
            )
            .await?;

        Ok(if let Some(row) = rows.first() {
            Some(row.try_get("block_number")?)
        } else {
            None
        })
    }

    pub async fn advance_indexing(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        checkpoint_block: i64,
        indexing_bundles: Vec<IndexingBundle>,
    ) -> anyhow::Result<(usize, usize)> {
        #[derive(Default)]
        struct AdvanceIndexingParams {
            pub valid_campaigns: usize,
            pub invalid_campaigns: usize,
            pub campaigns: InsertCampaignsParams,
            pub targets: InsertTargetsParams,
            pub distributables: InsertDistributablesParams,
            pub specifications: InsertSpecificationsParams,
        }

        #[derive(Default)]
        struct InsertCampaignsParams {
            pub ids: Vec<B256>,
            pub froms: Vec<NaiveDateTime>,
            pub tos: Vec<NaiveDateTime>,
            pub valids: Vec<bool>,
            pub created_ats: Vec<NaiveDateTime>,
            pub points: Vec<bool>,
        }

        #[derive(Default)]
        struct InsertTargetsParams {
            pub campaign_ids: Vec<B256>,
            pub chain_types: Vec<ChainType>,
            pub chain_ids: Vec<i32>,
            pub group_keys: Vec<CampaignTarget>,
            pub bodies: Vec<CampaignTarget>,
        }

        #[derive(Default)]
        struct InsertDistributablesParams {
            pub campaign_ids: Vec<B256>,
            pub assets: Vec<Address>,
            pub amounts: Vec<U256>,
            pub remainings: Vec<U256>,
        }

        #[derive(Default)]
        struct InsertSpecificationsParams {
            pub campaign_ids: Vec<B256>,
            pub bodies: Vec<Specification>,
        }

        let mut params = AdvanceIndexingParams::default();
        for bundle in indexing_bundles {
            if bundle.campaign.valid {
                params.valid_campaigns += 1;
            } else {
                params.invalid_campaigns += 1;
            }

            params.campaigns.ids.push(bundle.campaign.id);
            params.campaigns.froms.push(bundle.campaign.from);
            params.campaigns.tos.push(bundle.campaign.to);
            params.campaigns.valids.push(bundle.campaign.valid);
            params
                .campaigns
                .created_ats
                .push(bundle.campaign.created_at);
            params.campaigns.points.push(bundle.campaign.points);

            if let Some(target) = bundle.target {
                params.targets.campaign_ids.push(bundle.campaign.id);
                params.targets.chain_types.push(chain_type);
                params.targets.chain_ids.push(chain_id);
                params.targets.group_keys.push(target.groupable());
                params.targets.bodies.push(target);
            }

            for distributable in bundle.distributables {
                params.distributables.campaign_ids.push(bundle.campaign.id);
                params.distributables.assets.push(distributable.asset);
                params.distributables.amounts.push(distributable.amount);
                params
                    .distributables
                    .remainings
                    .push(distributable.remaining);
            }

            if let Some(specification) = bundle.specification {
                params.specifications.campaign_ids.push(bundle.campaign.id);
                params.specifications.bodies.push(specification);
            }
        }

        let mut client = self.0.get().await?;
        let transaction = client.transaction().await?;

        if !params.campaigns.ids.is_empty() {
            transaction
                .execute(
                    "INSERT INTO campaigns(
                        chain_type,
                        chain_id,
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at,
                        points
                    )
                    SELECT 
                        $1,
                        $2,
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at,
                        points
                    FROM UNNEST(
                        $3::BYTEA[],
                        $4::TIMESTAMP[],
                        $5::TIMESTAMP[],
                        $6::BOOLEAN[],
                        $7::TIMESTAMP[],
                        $8::BOOL[]
                    ) AS t(
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at,
                        points
                    )
                    ON CONFLICT (chain_type, chain_id, id) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &params.campaigns.ids,
                        &params.campaigns.froms,
                        &params.campaigns.tos,
                        &params.campaigns.valids,
                        &params.campaigns.created_ats,
                        &params.campaigns.points,
                    ],
                )
                .await
                .context("Could not insert new campaigns")?;

            if !params.targets.campaign_ids.is_empty() {
                transaction
                    .execute(
                        "INSERT INTO campaign_targets(
                            campaign_chain_type,
                            campaign_chain_id,
                            campaign_id,
                            chain_type,
                            chain_id,
                            group_key,
                            body
                        )
                        SELECT 
                            $1,
                            $2,
                            campaign_id,
                            chain_type,
                            chain_id,
                            group_key,
                            body
                        FROM UNNEST(
                            $3::BYTEA[],
                            $4::VARCHAR[],
                            $5::INTEGER[],
                            $6::JSONB[],
                            $7::JSONB[]
                        ) AS t(
                            campaign_id,
                            chain_type,
                            chain_id,
                            group_key,
                            body
                        )
                        ON CONFLICT (campaign_chain_type, campaign_chain_id, campaign_id) DO NOTHING",
                        &[
                            &chain_type,
                            &chain_id,
                            &params.targets.campaign_ids,
                            &params.targets.chain_types,
                            &params.targets.chain_ids,
                            &params.targets.group_keys,
                            &params.targets.bodies,
                        ],
                    )
                    .await
                    .context("Could not insert new campaign targets")?;
            }

            transaction
                .execute(
                    "INSERT INTO distributables(chain_type, chain_id, campaign_id, asset, amount, remaining)
                    SELECT $1, $2, campaign_id, asset, amount, remaining
                    FROM UNNEST($3::BYTEA[], $4::BYTEA[], $5::NUMERIC[], $6::NUMERIC[])
                    AS t(campaign_id, asset, amount, remaining)
                    ON CONFLICT (chain_type, chain_id, campaign_id, asset) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &params.distributables.campaign_ids,
                        &params.distributables.assets,
                        &params.distributables.amounts,
                        &params.distributables.remainings,
                    ],
                )
                .await
                .context("Could not insert new rewards")?;

            transaction
                .execute(
                    "INSERT INTO specifications(chain_type, chain_id, campaign_id, body)
                    SELECT $1, $2, campaign_id, body
                    FROM UNNEST($3::BYTEA[], $4::JSONB[])
                    AS t(campaign_id, body)
                    ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &params.specifications.campaign_ids,
                        &params.specifications.bodies,
                    ],
                )
                .await
                .context("Could not insert new specifications")?;
        }

        transaction
            .execute(
                "INSERT INTO checkpoints(chain_type, chain_id, id, block_number)
                VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_type, chain_id, id)
                DO UPDATE
                SET block_number = EXCLUDED.block_number",
                &[
                    &chain_type,
                    &chain_id,
                    &CAMPAIGNS_CHECKPOINT_ID,
                    &checkpoint_block,
                ],
            )
            .await
            .context("Could not update checkpoint")?;

        transaction.commit().await?;

        Ok((params.valid_campaigns, params.invalid_campaigns))
    }
}
