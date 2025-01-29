use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, FixedBytes, B256, U256};
use chrono::Utc;
use metrom_commons::types::specification::{KpiGoal, PriceRange};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio_postgres::{
    types::{ToSql, Type},
    Row,
};
use utoipa::ToSchema;

use crate::db::Db;

#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignStatus {
    Upcoming,
    Active,
    Expired,
}

pub struct Reward {
    pub address: Address,
    pub amount: U256,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KpiSpecificationWithMeasurement {
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measurement: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpecificationWithKpiMeasurement {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub whitelist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub blacklist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_range: Option<PriceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kpi: Option<KpiSpecificationWithMeasurement>,
}

pub enum CampaignDistributables {
    Rewards(Vec<Reward>),
    Points(U256),
}

pub struct LiquityV2Target {
    pub brand: String,
    pub collaterals: Vec<Address>,
}

pub enum CampaignTarget {
    AmmPoolLiquidity(Address),
    LiquityV2Debt(LiquityV2Target),
    LiquityV2Collateral(LiquityV2Target),
}

pub struct Campaign {
    pub chain_id: i32,
    pub id: B256,
    pub from: i32,
    pub to: i32,
    pub created_at: i32,
    pub updated_at: Option<i32>,
    pub snapshotted_at: Option<i32>,
    pub target: CampaignTarget,
    pub distributables: CampaignDistributables,
    pub specification: Option<SpecificationWithKpiMeasurement>,
}

#[derive(Error, Debug)]
pub enum GetCampaignsError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not deserialize the entities fetched from the database")]
    Deserialize(#[source] CampaignsFromRowsError),
}

#[derive(Error, Debug)]
pub enum GetCampaignByIdError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not deserialize the entities fetched from the database")]
    Deserialize(#[source] CampaignsFromRowsError),
    #[error("Could not find campaign with id {0} in chain with id {1}")]
    NotFound(B256, i32),
}

impl Db {
    pub async fn get_campaigns(
        &self,
        chain_id: Option<i32>,
        dex: Option<String>,
        status: Option<CampaignStatus>,
    ) -> Result<Vec<Campaign>, GetCampaignsError> {
        // in the following query we explicitly pick null as the kpi measurements as we
        // don't want to compute that when fetching multiple campaigns
        let mut query: String = "
            SELECT 
                c.chain_id,
                c.id,
                EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                p.address AS pool_address,
                lv2debt.brand AS liquity_v2_debt_brand,
                lv2debt.collaterals AS liquity_v2_debt_collaterals,
                lv2collateral.brand AS liquity_v2_collateral_brand,
                lv2collateral.collaterals AS liquity_v2_collateral_collaterals,
                po.amount AS points,
                r.token_address AS reward_address,
                r.amount AS reward_amount,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns c
                LEFT JOIN amm_pools p ON p.chain_id = c.chain_id
                    AND c.id = p.campaign_id
                LEFT JOIN liquity_v2_debt_targets lv2debt ON lv2debt.chain_id = c.chain_id
                    AND c.id = lv2debt.campaign_id
                LEFT JOIN liquity_v2_collateral_targets lv2collateral ON lv2collateral.chain_id = c.chain_id
                    AND c.id = lv2collateral.campaign_id
                LEFT JOIN rewards r ON r.chain_id = c.chain_id
                    AND c.id = r.campaign_id
                LEFT JOIN points po ON po.chain_id = c.chain_id
                    AND c.id = po.campaign_id
                LEFT JOIN specifications s ON c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            WHERE c.valid = TRUE"
            .into();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![];

        if let Some(chain_id) = chain_id.as_ref() {
            params.push((chain_id, Type::INT4));
            query.push_str(&format!(" AND c.chain_id = ${}", params.len()));
        }

        if let Some(dex) = dex.as_ref() {
            params.push((dex, Type::VARCHAR));
            query.push_str(&format!(" AND p.dex = ${}", params.len()));
        }

        let now = Utc::now().naive_utc();
        if let Some(status) = status.as_ref() {
            params.push((&now, Type::TIMESTAMP));
            let param_index = params.len();
            query.push_str(&match status {
                CampaignStatus::Upcoming => format!(" AND c.from > ${param_index}"),
                CampaignStatus::Active => {
                    format!(" AND c.from <= ${param_index} AND c.to >= ${param_index}")
                }
                CampaignStatus::Expired => format!(" AND c.to < ${param_index}"),
            });
        }

        let rows = self
            .0
            .get()
            .await
            .map_err(GetCampaignsError::Connect)?
            .query_typed(&query, &params)
            .await
            .map_err(GetCampaignsError::Fetch)?;

        campaigns_from_rows(rows).map_err(GetCampaignsError::Deserialize)
    }

    pub async fn get_campaigns_by_chain_id_and_id(
        &self,
        chain_id_and_ids: Vec<(i32, B256)>,
    ) -> Result<Vec<Campaign>, GetCampaignsError> {
        let (chain_ids, campaign_ids) = chain_id_and_ids.into_iter().fold(
            (vec![], vec![]),
            |mut acc, (chain_id, campaign_id)| {
                acc.0.push(chain_id);
                acc.1.push(campaign_id);

                acc
            },
        );

        let rows = self
            .0
            .get()
            .await
            .map_err(GetCampaignsError::Connect)?
            .query_typed(
                // in the following query we explicitly pick null as the kpi measurements as we
                // don't want to compute that when fetching multiple campaigns
                "SELECT 
                    c.chain_id,
                    c.id,
                    EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                    EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                    EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                    EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                    EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                    p.address AS pool_address,
                    lv2debt.brand AS liquity_v2_debt_brand,
                    lv2debt.collaterals AS liquity_v2_debt_collaterals,
                    lv2collateral.brand AS liquity_v2_collateral_brand,
                    lv2collateral.collaterals AS liquity_v2_collateral_collaterals,
                    po.amount AS points,
                    r.token_address AS reward_address,
                    r.amount AS reward_amount,
                    s.body AS specification,
                    NULL::DOUBLE PRECISION AS kpi_measurement
                FROM campaigns c
                    LEFT JOIN amm_pools p ON p.chain_id = c.chain_id AND c.id = p.campaign_id
                    LEFT JOIN liquity_v2_debt_targets lv2debt ON lv2debt.chain_id = c.chain_id AND c.id = lv2debt.campaign_id
                    LEFT JOIN liquity_v2_collateral_targets lv2collateral ON lv2collateral.chain_id = c.chain_id AND c.id = lv2collateral.campaign_id
                    LEFT JOIN rewards r ON r.chain_id = c.chain_id AND c.id = r.campaign_id
                    LEFT JOIN points po ON po.chain_id = c.chain_id AND c.id = po.campaign_id
                    LEFT JOIN specifications s ON c.chain_id = s.chain_id AND c.id = s.campaign_id
                WHERE c.valid = TRUE
                    AND (c.chain_id, c.id) IN (SELECT UNNEST($1::INTEGER[]), UNNEST($2::BYTEA[]))",
                &[
                    (&chain_ids, Type::INT4_ARRAY),
                    (&campaign_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .map_err(GetCampaignsError::Fetch)?;

        campaigns_from_rows(rows).map_err(GetCampaignsError::Deserialize)
    }

    pub async fn get_campaign_by_id(
        &self,
        chain_id: i32,
        id: B256,
    ) -> Result<Campaign, GetCampaignByIdError> {
        let rows = self
                .0
                .get()
                .await
                .map_err(GetCampaignByIdError::Connect)?
                .query_typed(
                    "WITH average_kpi_measurement AS (
                        SELECT AVG(percentage) AS percentage
                        FROM kpi_measurements
                        WHERE chain_id = $1 AND campaign_id = $2
                    )
                    SELECT 
                        c.chain_id,
                        c.id,
                        EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                        EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                        EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                        EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                        EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                        p.address AS pool_address,
                        lv2debt.brand AS liquity_v2_debt_brand,
                        lv2debt.collaterals AS liquity_v2_debt_collaterals,
                        lv2collateral.brand AS liquity_v2_collateral_brand,
                        lv2collateral.collaterals AS liquity_v2_collateral_collaterals,
                        po.amount AS points,
                        r.token_address AS reward_address,
                        r.amount AS reward_amount,
                        s.body AS specification,
                        a.percentage AS kpi_measurement
                    FROM campaigns c
                        LEFT JOIN amm_pools p ON p.chain_id = c.chain_id AND c.id = p.campaign_id
                        LEFT JOIN liquity_v2_debt_targets lv2debt ON c.chain_id = lv2debt.chain_id AND c.id = lv2debt.campaign_id
                        LEFT JOIN liquity_v2_collateral_targets lv2collateral ON c.chain_id = lv2collateral.chain_id AND c.id = lv2collateral.campaign_id
                        LEFT JOIN rewards r ON r.chain_id = c.chain_id AND c.id = r.campaign_id
                        LEFT JOIN points po ON po.chain_id = c.chain_id AND c.id = po.campaign_id
                        JOIN average_kpi_measurement a ON TRUE
                        LEFT JOIN specifications s ON c.chain_id = s.chain_id AND c.id = s.campaign_id
                    WHERE c.valid = TRUE 
                        AND c.chain_id = $1
                        AND c.id = $2",
                    &[(&chain_id, Type::INT4), (&id, Type::BYTEA)],
                )
                .await
                .map_err(GetCampaignByIdError::Fetch)?;

        campaigns_from_rows(rows)
            .map_err(GetCampaignByIdError::Deserialize)?
            .into_iter()
            .next()
            .ok_or(GetCampaignByIdError::NotFound(id, chain_id))
    }
}

#[derive(Error, Debug)]
pub enum CampaignsFromRowsError {
    #[error("Could not extract data from the query result")]
    Extract(#[source] tokio_postgres::Error),
    #[error("No points nor rewards are attached to the campaign with id {0}")]
    NoDistributables(B256),
    #[error("No target is attached to the campaign with id {0}")]
    NoTarget(B256),
    #[error("Row with no reward returned for rewards campaign with id {0}")]
    NoReward(B256),
}

pub fn campaigns_from_rows(rows: Vec<Row>) -> Result<Vec<Campaign>, CampaignsFromRowsError> {
    let mut campaigns = HashMap::new();
    for row in rows.into_iter() {
        let chain_id: i32 = row
            .try_get("chain_id")
            .map_err(CampaignsFromRowsError::Extract)?;
        let id = row.try_get("id").map_err(CampaignsFromRowsError::Extract)?;

        let points: Option<U256> = row
            .try_get("points")
            .map_err(CampaignsFromRowsError::Extract)?;

        let reward = if let Some(address) = row
            .try_get::<_, Option<FixedBytes<20>>>("reward_address")
            .map_err(CampaignsFromRowsError::Extract)?
        {
            Some(Reward {
                address: Address(address),
                amount: row
                    .try_get("reward_amount")
                    .map_err(CampaignsFromRowsError::Extract)?,
            })
        } else {
            None
        };

        match campaigns.entry((chain_id, id)) {
            Entry::Vacant(entry) => {
                let specification: Option<metrom_commons::types::specification::Specification> =
                    row.try_get("specification")
                        .map_err(CampaignsFromRowsError::Extract)?;
                let kpi_measurement: Option<f64> = row
                    .try_get("kpi_measurement")
                    .map_err(CampaignsFromRowsError::Extract)?;

                let distributables = if let Some(points) = points {
                    CampaignDistributables::Points(points)
                } else if let Some(reward) = reward {
                    CampaignDistributables::Rewards(vec![reward])
                } else {
                    return Err(CampaignsFromRowsError::NoDistributables(id));
                };

                let pool_address: Option<FixedBytes<20>> = row
                    .try_get("pool_address")
                    .map_err(CampaignsFromRowsError::Extract)?;

                let liquity_v2_debt_brand: Option<String> = row
                    .try_get("liquity_v2_debt_brand")
                    .map_err(CampaignsFromRowsError::Extract)?;

                let liquity_v2_collateral_brand: Option<String> = row
                    .try_get("liquity_v2_collateral_brand")
                    .map_err(CampaignsFromRowsError::Extract)?;

                let target = if let Some(address) = pool_address {
                    CampaignTarget::AmmPoolLiquidity(Address(address))
                } else if let Some(brand) = liquity_v2_debt_brand {
                    let liquity_v2_debt_collaterals: Vec<FixedBytes<20>> = row
                        .try_get("liquity_v2_debt_collaterals")
                        .map_err(CampaignsFromRowsError::Extract)?;

                    CampaignTarget::LiquityV2Debt(LiquityV2Target {
                        brand,
                        collaterals: liquity_v2_debt_collaterals
                            .into_iter()
                            .map(Address)
                            .collect(),
                    })
                } else if let Some(brand) = liquity_v2_collateral_brand {
                    let liquity_v2_collateral_collaterals: Vec<FixedBytes<20>> = row
                        .try_get("liquity_v2_collateral_collaterals")
                        .map_err(CampaignsFromRowsError::Extract)?;

                    CampaignTarget::LiquityV2Collateral(LiquityV2Target {
                        brand,
                        collaterals: liquity_v2_collateral_collaterals
                            .into_iter()
                            .map(Address)
                            .collect(),
                    })
                } else {
                    return Err(CampaignsFromRowsError::NoTarget(id));
                };

                entry.insert(Campaign {
                    chain_id,
                    id,
                    from: row
                        .try_get("from")
                        .map_err(CampaignsFromRowsError::Extract)?,
                    to: row.try_get("to").map_err(CampaignsFromRowsError::Extract)?,
                    created_at: row
                        .try_get("created_at")
                        .map_err(CampaignsFromRowsError::Extract)?,
                    updated_at: row
                        .try_get("updated_at")
                        .map_err(CampaignsFromRowsError::Extract)?,
                    snapshotted_at: row
                        .try_get("snapshotted_at")
                        .map_err(CampaignsFromRowsError::Extract)?,
                    target,
                    distributables,
                    specification: specification.map(|specification| {
                        SpecificationWithKpiMeasurement {
                            blacklist: specification.blacklist,
                            whitelist: specification.whitelist,
                            price_range: specification.price_range,
                            kpi: specification
                                .kpi
                                .map(|kpi| KpiSpecificationWithMeasurement {
                                    minimum_payout_percentage: kpi.minimum_payout_percentage,
                                    goal: kpi.goal,
                                    measurement: kpi_measurement,
                                }),
                        }
                    }),
                });
            }
            Entry::Occupied(entry) => {
                // The points table is in a 1:1 relationship with the campaigns table,
                // so if we arrive here it must be that we're dealing with a rewards
                // campaign, as it means that multiple rows for a single campaign id were
                // returned from the database (due to the join with the rewards table).
                // That's why we throw if:
                // 1. No reward was constructed from the now analyzed row
                // 2. The given campaign has a points distributable
                let reward = reward.ok_or(CampaignsFromRowsError::NoReward(id))?;
                match entry.into_mut().distributables {
                    CampaignDistributables::Rewards(ref mut rewards) => rewards.push(reward),
                    CampaignDistributables::Points(_) => {
                        return Err(CampaignsFromRowsError::NoReward(id))
                    }
                };
            }
        };
    }

    Ok(campaigns.into_values().collect())
}
