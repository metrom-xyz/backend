use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, FixedBytes, B256, U256};
use chrono::Utc;
use metrom_commons::types::specification::KpiGoal;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio_postgres::{
    types::{ToSql, Type},
    Row,
};
use utoipa::ToSchema;

use crate::db::{Db, ReadDbError};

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
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub whitelist: Option<Vec<Address>>,
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub blacklist: Option<Vec<Address>>,
    pub kpi: Option<KpiSpecificationWithMeasurement>,
}

pub struct Campaign {
    pub chain_id: i32,
    pub id: B256,
    pub from: i32,
    pub to: i32,
    pub created_at: i32,
    pub snapshotted_at: Option<i32>,
    pub pool_address: Address,
    pub points: Option<U256>,
    pub rewards: Vec<Reward>,
    pub specification: Option<SpecificationWithKpiMeasurement>,
}

#[derive(Error, Debug)]
pub enum GetCampaignByIdError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not deserialize the entities fetched from the database")]
    Deserialize(#[source] tokio_postgres::Error),
    #[error("Could not find campaign with id {0} in chain with id {1}")]
    NotFound(B256, i32),
}

impl Db {
    pub async fn get_campaigns(
        &self,
        chain_id: Option<i32>,
        dex: Option<String>,
        status: Option<CampaignStatus>,
    ) -> Result<Vec<Campaign>, ReadDbError> {
        // in the following query we explicitly pick null as the kpi measurements as we
        // don't want to compute that when fetching multiple campaigns
        let mut query: String = "
            SELECT 
                c.chain_id,
                c.id,
                EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                c.pool_address,
                c.points,
                r.token_address AS reward_address,
                r.amount AS reward_amount,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns c 
                LEFT JOIN rewards r ON r.chain_id = c.chain_id
                    AND c.id = r.campaign_id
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
            query.push_str(&format!(" AND c.dex = ${}", params.len()));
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
            .map_err(ReadDbError::Connect)?
            .query_typed(&query, &params)
            .await
            .map_err(ReadDbError::Fetch)?;

        campaigns_from_rows(rows).map_err(ReadDbError::Deserialize)
    }

    pub async fn get_campaigns_by_chain_id_and_id(
        &self,
        chain_id_and_ids: Vec<(i32, B256)>,
    ) -> Result<Vec<Campaign>, ReadDbError> {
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
            .map_err(ReadDbError::Connect)?
            .query_typed(
                // in the following query we explicitly pick null as the kpi measurements as we
                // don't want to compute that when fetching multiple campaigns
                "SELECT 
                    c.chain_id,
                    c.id,
                    EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                    EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                    EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                    EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                    c.pool_address,
                    c.points,
                    r.token_address AS reward_address,
                    r.amount AS reward_amount,
                    s.body AS specification,
                    NULL::DOUBLE PRECISION AS kpi_measurement
                FROM campaigns c
                    LEFT JOIN rewards r ON r.chain_id = c.chain_id AND c.id = r.campaign_id
                    LEFT JOIN specifications s ON c.chain_id = s.chain_id AND c.id = s.campaign_id
                WHERE c.valid = TRUE
                    AND (c.chain_id, c.id) IN (SELECT UNNEST($1::INTEGER[]), UNNEST($2::BYTEA[]))",
                &[
                    (&chain_ids, Type::INT4_ARRAY),
                    (&campaign_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        campaigns_from_rows(rows).map_err(ReadDbError::Deserialize)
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
                        EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                        c.pool_address,
                        c.points,
                        r.token_address AS reward_address,
                        r.amount AS reward_amount,
                        s.body AS specification,
                        a.percentage AS kpi_measurement
                    FROM campaigns c
                        LEFT JOIN rewards r ON r.chain_id = c.chain_id AND c.id = r.campaign_id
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

pub fn campaigns_from_rows(rows: Vec<Row>) -> Result<Vec<Campaign>, tokio_postgres::Error> {
    let mut campaigns = HashMap::new();
    for row in rows.into_iter() {
        let chain_id: i32 = row.try_get("chain_id")?;
        let id = row.try_get("id")?;

        let entry = campaigns.entry((chain_id, id));
        let entry = match entry {
            Entry::Vacant(entry) => {
                let specification: Option<metrom_commons::types::specification::Specification> =
                    row.try_get("specification")?;
                let kpi_measurement: Option<f64> = row.try_get("kpi_measurement")?;

                entry.insert(Campaign {
                    chain_id,
                    id,
                    from: row.try_get("from")?,
                    to: row.try_get("to")?,
                    created_at: row.try_get("created_at")?,
                    snapshotted_at: row.try_get("snapshotted_at")?,
                    pool_address: Address(row.try_get("pool_address")?),
                    points: row.try_get("points")?,
                    rewards: vec![],
                    specification: specification.map(|specification| {
                        SpecificationWithKpiMeasurement {
                            blacklist: specification.blacklist,
                            whitelist: specification.whitelist,
                            kpi: specification
                                .kpi
                                .map(|kpi| KpiSpecificationWithMeasurement {
                                    minimum_payout_percentage: kpi.minimum_payout_percentage,
                                    goal: kpi.goal,
                                    measurement: kpi_measurement,
                                }),
                        }
                    }),
                })
            }
            Entry::Occupied(entry) => entry.into_mut(),
        };

        let reward_address: Option<FixedBytes<20>> = row.try_get("reward_address")?;
        if let Some(address) = reward_address {
            entry.rewards.push(Reward {
                address: Address(address),
                amount: row.try_get("reward_amount")?,
            });
        } else {
            break;
        }
    }

    Ok(campaigns.into_values().collect())
}
