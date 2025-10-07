use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::B256;
use anyhow::Context;
use chrono::Utc;
use metrom_commons::types::{
    address::Address,
    campaign_target::CampaignTarget,
    chain_type::ChainType,
    distributable::Distributable,
    specification::{KpiGoal, PriceRange, Weighting},
};
use serde::{Deserialize, Serialize};
use tokio_postgres::{
    Row,
    types::{ToSql, Type},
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
    pub weighting: Option<Weighting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kpi: Option<KpiSpecificationWithMeasurement>,
}

pub struct Campaign {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: B256,
    pub from: i32,
    pub to: i32,
    pub created_at: i32,
    pub updated_at: Option<i32>,
    pub snapshotted_at: Option<i32>,
    pub target: CampaignTarget,
    pub distributables: Vec<Distributable>,
    pub specification: Option<SpecificationWithKpiMeasurement>,
}

impl Campaign {
    pub fn ended(&self) -> bool {
        Utc::now().timestamp() >= self.to as i64
    }
}

impl Db {
    pub async fn get_campaigns(
        &self,
        chain_type: Option<ChainType>,
        chain_id: Option<i32>,
        protocol: Option<String>,
        status: Option<CampaignStatus>,
    ) -> anyhow::Result<Vec<Campaign>> {
        // in the following query we explicitly pick null as the kpi measurements as we
        // don't want to compute that when fetching multiple campaigns
        let mut query: String = "
            SELECT 
                c.chain_type,
                c.chain_id,
                c.id,
                EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                t.body AS target,
                d.asset AS distributable_asset,
                d.amount AS distributable_amount,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            WHERE c.valid = TRUE"
            .into();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![];

        if let Some(chain_type) = chain_type.as_ref() {
            params.push((chain_type, Type::VARCHAR));
            query.push_str(&format!(" AND c.chain_type = ${}", params.len()));
        }

        if let Some(chain_id) = chain_id.as_ref() {
            params.push((chain_id, Type::INT4));
            query.push_str(&format!(" AND c.chain_id = ${}", params.len()));
        }

        if let Some(protocol) = protocol.as_ref() {
            params.push((protocol, Type::VARCHAR));
            query.push_str(&format!(
                " AND COALESCE(t.body->>'dex', t.body->>'brand', t.body->>'bridge_brand') = ${}",
                params.len()
            ));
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

        let rows = self.0.get().await?.query_typed(&query, &params).await?;

        campaigns_from_rows(rows)
    }

    pub async fn get_campaigns_by_chain_type_chain_id_and_id(
        &self,
        chain_type_chain_id_and_ids: Vec<(ChainType, i32, B256)>,
    ) -> anyhow::Result<Vec<Campaign>> {
        let (chain_types, chain_ids, campaign_ids) = chain_type_chain_id_and_ids.into_iter().fold(
            (vec![], vec![], vec![]),
            |mut acc, (chain_type, chain_id, campaign_id)| {
                acc.0.push(chain_type);
                acc.1.push(chain_id);
                acc.2.push(campaign_id);

                acc
            },
        );

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                // in the following query we explicitly pick null as the kpi measurements as we
                // don't want to compute that when fetching multiple campaigns
                "SELECT 
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                    EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                    EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                    EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                    EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                    t.body AS target,
                    d.asset AS distributable_asset,
                    d.amount AS distributable_amount,
                    s.body AS specification,
                    NULL::DOUBLE PRECISION AS kpi_measurement
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    JOIN distributables d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                    LEFT JOIN specifications s ON c.chain_type = s.chain_type
                        AND c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.valid = TRUE
                    AND (c.chain_type, c.chain_id, c.id) IN (
                        SELECT UNNEST($1::VARCHAR[]), UNNEST($2::INTEGER[]), UNNEST($3::BYTEA[])
                    )",
                &[
                    (&chain_types, Type::VARCHAR_ARRAY),
                    (&chain_ids, Type::INT4_ARRAY),
                    (&campaign_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        campaigns_from_rows(rows)
    }

    pub async fn get_campaign_by_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: B256,
    ) -> anyhow::Result<Campaign> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "WITH average_kpi_measurement AS (
                        SELECT AVG(LEAST(percentage, 1)) AS percentage
                        FROM kpi_measurements
                        WHERE chain_type = $1
                            AND chain_id = $2
                            AND campaign_id = $3
                    )
                    SELECT 
                        c.chain_type,
                        c.chain_id,
                        c.id,
                        EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                        EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                        EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                        EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                        EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                        t.body AS target,
                        d.asset AS distributable_asset,
                        d.amount AS distributable_amount,
                        s.body AS specification,
                        a.percentage AS kpi_measurement
                    FROM campaigns c
                        JOIN campaign_targets t ON c.chain_type = t.chain_type
                            AND c.chain_id = t.chain_id
                            AND c.id = t.campaign_id
                        JOIN distributables d ON c.chain_type = d.chain_type
                            AND c.chain_id = d.chain_id
                            AND c.id = d.campaign_id
                        JOIN average_kpi_measurement a ON TRUE
                        LEFT JOIN specifications s ON c.chain_type = s.chain_type
                            AND c.chain_id = s.chain_id
                            AND c.id = s.campaign_id
                    WHERE c.valid = TRUE 
                        AND c.chain_type = $1
                        AND c.chain_id = $2
                        AND c.id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&id, Type::BYTEA),
                ],
            )
            .await?;

        campaigns_from_rows(rows)?
            .into_iter()
            .next()
            .with_context(|| format!("Campaign with id {id} in chain with type {chain_type} and id {chain_id} not found"))
    }
}

pub fn campaigns_from_rows(rows: Vec<Row>) -> anyhow::Result<Vec<Campaign>> {
    let mut campaigns: HashMap<(ChainType, i32, B256), Campaign> = HashMap::new();
    for row in rows.into_iter() {
        let chain_type: ChainType = row.try_get("chain_type")?;
        let chain_id: i32 = row.try_get("chain_id")?;
        let id = row.try_get("id")?;

        let distributable = Distributable {
            amount: row.try_get("distributable_amount")?,
            asset: row.try_get("distributable_asset")?,
        };

        match campaigns.entry((chain_type, chain_id, id)) {
            Entry::Vacant(entry) => {
                let target: CampaignTarget = row.try_get("target")?;

                let specification: Option<metrom_commons::types::specification::Specification> =
                    row.try_get("specification")?;

                let kpi_measurement: Option<f64> = row.try_get("kpi_measurement")?;

                entry.insert(Campaign {
                    chain_type,
                    chain_id,
                    id,
                    from: row.try_get("from")?,
                    to: row.try_get("to")?,
                    created_at: row.try_get("created_at")?,
                    updated_at: row.try_get("updated_at")?,
                    snapshotted_at: row.try_get("snapshotted_at")?,
                    target,
                    distributables: vec![distributable],
                    specification: specification.map(|specification| {
                        SpecificationWithKpiMeasurement {
                            blacklist: specification.blacklist,
                            whitelist: specification.whitelist,
                            price_range: specification.price_range,
                            weighting: specification.weighting,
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
                // returned from the database (due to the join with the distributables table).
                // That's why we throw if an address is present in the distributable, as that
                // indicates a rewards distributable, which we don't expect here.
                distributable.asset.with_context(|| {
                    format!("Multiple rows returned for points campaign with id {id}")
                })?;
                entry.into_mut().distributables.push(distributable);
            }
        };
    }

    Ok(campaigns.into_values().collect())
}
