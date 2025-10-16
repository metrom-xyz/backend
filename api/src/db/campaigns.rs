use std::{
    collections::{HashMap, hash_map::Entry},
    fmt::Write,
};

use alloy::primitives::{B256, U256};
use anyhow::Context;
use metrom_commons::types::{
    address::Address,
    campaign_target::CampaignTarget,
    chain_type::ChainType,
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

#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignOrderBy {
    Apr,
    UsdTvl,
    CreatedAt,
}

#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignType {
    Rewards,
    Points,
}

#[derive(Debug, Default)]
pub struct CampaignFilters {
    pub chain_type: Option<ChainType>,
    pub chain_id: Option<i32>,
    pub r#type: Option<CampaignType>,
    pub protocol: Option<String>,
    pub status: Option<CampaignStatus>,
    pub tvl_range: Option<(f64, f64)>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KpiSpecificationWithMeasurement {
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measurement: Option<f64>,
}

pub struct PricedDistributable {
    pub asset: Option<Address>,
    pub amount: U256,
    pub usd_price: Option<f64>,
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
    pub distributables: Vec<PricedDistributable>,
    pub apr: Option<f64>,
    pub usd_tvl: Option<f64>,
    pub specification: Option<SpecificationWithKpiMeasurement>,
}

pub struct PaginatedCampaigns {
    pub total_items: i64,
    pub campaigns: Vec<Campaign>,
}

impl Db {
    pub async fn get_campaigns(
        &self,
        page_index: i32,
        page_size: i32,
        order_by: CampaignOrderBy,
        order_direction_asc: bool,
        filters: CampaignFilters,
    ) -> anyhow::Result<PaginatedCampaigns> {
        // in the following query we explicitly pick null as the kpi measurements as we
        // don't want to compute that when fetching multiple campaigns

        let mut where_clause: String = "c.valid = TRUE".into();
        let mut count_params: Vec<(&(dyn ToSql + Sync), Type)> = vec![];

        if let Some(ref chain_type) = filters.chain_type {
            write!(
                where_clause,
                " AND c.chain_type = ${}",
                count_params.len() + 1
            )
            .unwrap();
            count_params.push((chain_type, Type::VARCHAR));
        }

        if let Some(ref chain_id) = filters.chain_id {
            write!(
                where_clause,
                " AND c.chain_id = ${}",
                count_params.len() + 1
            )
            .unwrap();
            count_params.push((chain_id, Type::INT4));
        }

        if let Some(ref r#type) = filters.r#type {
            where_clause.push_str(match r#type {
                CampaignType::Points => " AND d.asset IS NULL",
                CampaignType::Rewards => " AND d.asset IS NOT NULL",
            });
        }

        if let Some(ref protocol) = filters.protocol {
            write!(
                where_clause,
                " AND COALESCE(t.body->>'dex', t.body->>'brand', t.body->>'bridge_brand') = ${}",
                count_params.len() + 1
            )
            .unwrap();
            count_params.push((protocol, Type::VARCHAR));
        }

        if let Some(ref status) = filters.status {
            where_clause.push_str(match status {
                CampaignStatus::Upcoming => " AND c.from > NOW()",
                CampaignStatus::Active => " AND c.from <= NOW() AND c.to >= NOW()",
                CampaignStatus::Expired => " AND c.to < NOW()",
            });
        }

        if let Some(ref tvl_range) = filters.tvl_range {
            write!(
                where_clause,
                " AND a.usd_tvl BETWEEN ${} AND ${}",
                count_params.len() + 1,
                count_params.len() + 2
            )
            .unwrap();
            count_params.push((&tvl_range.0, Type::FLOAT8));
            count_params.push((&tvl_range.1, Type::FLOAT8));
        }

        let count_query: String = format!(
            "SELECT COUNT(DISTINCT (c.chain_type, c.chain_id, c.id)) AS total_items
            FROM campaigns c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN (
                    SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                        chain_type,
                        chain_id,
                        campaign_id,
                        usd_tvl
                    FROM api_data
                    ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
                ) a ON c.chain_type = a.chain_type
                    AND c.chain_id = a.chain_id
                    AND c.id = a.campaign_id
            WHERE {where_clause}",
        );

        // clone params just for extra safety
        let mut data_params = count_params.clone();

        let connection = self.0.get().await?;
        let rows = connection.query_typed(&count_query, &count_params).await?;
        let rows_len = rows.len();
        if rows_len != 1 {
            anyhow::bail!(
                "Expected exactly one row to be returned in count query, got {rows_len} instead"
            );
        }
        let total_items: i64 = rows.first().unwrap().try_get("total_items")?;

        let mut data_query: String = format!(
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
                dp.usd_price AS distributable_usd_price,
                a.apr,
                a.usd_tvl,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN (
                    SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                        chain_type,
                        chain_id,
                        campaign_id,
                        apr,
                        usd_tvl
                    FROM api_data
                    ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
                ) a ON c.chain_type = a.chain_type
                    AND c.chain_id = a.chain_id
                    AND c.id = a.campaign_id
                LEFT JOIN (
                    SELECT DISTINCT ON (distributable_id)
                        distributable_id,
                        usd_price
                    FROM distributable_usd_prices
                    ORDER BY distributable_id, inserted_at DESC
                ) dp ON dp.distributable_id = d.id
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            WHERE {where_clause}",
        );

        let order_col = match order_by {
            CampaignOrderBy::Apr => "a.apr",
            CampaignOrderBy::UsdTvl => "a.usd_tvl",
            CampaignOrderBy::CreatedAt => "c.created_at",
        };
        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        write!(data_query, " ORDER BY {order_col} {order_direction}").unwrap();

        write!(
            data_query,
            " LIMIT ${} OFFSET ${}",
            data_params.len() + 1,
            data_params.len() + 2
        )
        .unwrap();
        let limit = page_size;
        let offset = page_index * page_size;
        data_params.push((&limit, Type::INT4));
        data_params.push((&offset, Type::INT4));

        let rows = connection.query_typed(&data_query, &data_params).await?;
        let campaigns = campaigns_from_rows(rows)?;

        Ok(PaginatedCampaigns {
            total_items,
            campaigns,
        })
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
                    dp.usd_price AS distributable_usd_price,
                    a.apr,
                    a.usd_tvl,
                    s.body AS specification,
                    kpi.percentage AS kpi_measurement
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    JOIN distributables d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                    JOIN average_kpi_measurement kpi ON TRUE
                    LEFT JOIN (
                        SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                            chain_type,
                            chain_id,
                            campaign_id,
                            apr,
                            usd_tvl
                        FROM api_data
                        ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
                    ) a ON c.chain_type = a.chain_type
                        AND c.chain_id = a.chain_id
                        AND c.id = a.campaign_id
                    LEFT JOIN (
                        SELECT DISTINCT ON (distributable_id)
                            distributable_id,
                            usd_price
                        FROM distributable_usd_prices
                        ORDER BY distributable_id, inserted_at DESC
                    ) dp ON dp.distributable_id = d.id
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

        let priced_distributable = PricedDistributable {
            asset: row.try_get("distributable_asset")?,
            amount: row.try_get("distributable_amount")?,
            usd_price: row.try_get("distributable_usd_price")?,
        };

        match campaigns.entry((chain_type, chain_id, id)) {
            Entry::Vacant(entry) => {
                let target: CampaignTarget = row.try_get("target")?;

                let specification: Option<metrom_commons::types::specification::Specification> =
                    row.try_get("specification")?;

                let kpi_measurement: Option<f64> = row.try_get("kpi_measurement")?;

                let apr: Option<f64> = row.try_get("apr")?;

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
                    distributables: vec![priced_distributable],
                    apr: if let Some(apr) = apr {
                        if apr == 0.0 { None } else { Some(apr) }
                    } else {
                        None
                    },
                    usd_tvl: row.try_get("usd_tvl")?,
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
                priced_distributable.asset.with_context(|| {
                    format!("Multiple rows returned for points campaign with id {id}")
                })?;
                entry.into_mut().distributables.push(priced_distributable);
            }
        };
    }

    Ok(campaigns.into_values().collect())
}
