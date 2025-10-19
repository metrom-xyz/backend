use std::{fmt::Write, str::FromStr};

use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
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

#[derive(Serialize, Deserialize, Debug, ToSchema, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignStatus {
    Upcoming,
    Active,
    Expired,
}

impl FromStr for CampaignStatus {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "upcoming" => Self::Upcoming,
            "active" => Self::Active,
            "expired" => Self::Expired,
            _ => anyhow::bail!("Invalid campaign status value {s}"),
        })
    }
}

#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignOrderBy {
    Apr,
    UsdTvl,
    From,
    DailyUsdRewards,
}

#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[schema(rename_all = "kebab-case")]
pub enum CampaignType {
    Rewards,
    Points,
}

#[derive(Debug, Default)]
pub struct CampaignFilters {
    pub chain_types: Option<Vec<ChainType>>,
    pub chain_ids: Option<Vec<i32>>,
    pub protocols: Option<Vec<String>>,
    pub statuses: Option<Vec<CampaignStatus>>,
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
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub snapshotted_at: Option<NaiveDateTime>,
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
        r#type: CampaignType,
        order_by: CampaignOrderBy,
        order_direction_asc: bool,
        filters: CampaignFilters,
    ) -> anyhow::Result<PaginatedCampaigns> {
        let mut where_clause = format!(
            "c.valid = TRUE {}",
            match r#type {
                CampaignType::Points => "AND d.asset IS NULL",
                CampaignType::Rewards => "AND d.asset IS NOT NULL",
            }
        );

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![];

        if let Some(ref chain_types) = filters.chain_types {
            write!(
                where_clause,
                " AND c.chain_type = ANY(${})",
                params.len() + 1
            )
            .unwrap();
            params.push((chain_types, Type::VARCHAR_ARRAY));
        }

        if let Some(ref chain_ids) = filters.chain_ids {
            write!(where_clause, " AND c.chain_id = ANY(${})", params.len() + 1).unwrap();
            params.push((chain_ids, Type::INT4_ARRAY));
        }

        if let Some(ref protocols) = filters.protocols {
            write!(
                where_clause,
                " AND COALESCE(t.body->>'dex', t.body->>'brand', t.body->>'bridge_brand') = ANY(${})",
                params.len() + 1
            ).unwrap();
            params.push((protocols, Type::VARCHAR_ARRAY));
        }

        if let Some(ref statuses) = filters.statuses {
            let mut or_chain = vec![];
            for status in statuses {
                match status {
                    CampaignStatus::Upcoming => or_chain.push("c.\"from\" > NOW()"),
                    CampaignStatus::Active => {
                        or_chain.push("c.\"from\" <= NOW() AND c.\"to\" >= NOW()")
                    }
                    CampaignStatus::Expired => or_chain.push("c.\"to\" < NOW()"),
                }
            }
            write!(where_clause, " AND ({})", or_chain.join(" OR ")).unwrap();
        }

        if let Some(ref tvl_range) = filters.tvl_range {
            write!(
                where_clause,
                " AND a.usd_tvl BETWEEN ${} AND ${}",
                params.len() + 1,
                params.len() + 2
            )
            .unwrap();
            params.push((&tvl_range.0, Type::FLOAT8));
            params.push((&tvl_range.1, Type::FLOAT8));
        }

        const COMPLEX_ORDER_BY_TEMPLATE: &str = "{status_rank} ASC,
            CASE WHEN {status_rank} = 1 THEN {order_column} END {order_direction} NULLS LAST,
            CASE WHEN {status_rank} = 2 THEN c.\"from\" END ASC,
            CASE WHEN {status_rank} = 3 THEN c.\"to\" END DESC";

        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        let (inner_order_clause, outer_order_clause) = match order_by {
            CampaignOrderBy::Apr => (
                COMPLEX_ORDER_BY_TEMPLATE
                    .replace("{status_rank}", "status_rank")
                    .replace("{order_column}", "lad.apr")
                    .replace("{order_direction}", order_direction),
                COMPLEX_ORDER_BY_TEMPLATE
                    .replace("{status_rank}", "p.status_rank")
                    .replace("{order_column}", "lad.apr")
                    .replace("{order_direction}", order_direction),
            ),
            CampaignOrderBy::UsdTvl => (
                COMPLEX_ORDER_BY_TEMPLATE
                    .replace("{status_rank}", "status_rank")
                    .replace("{order_column}", "lad.usd_tvl")
                    .replace("{order_direction}", order_direction),
                COMPLEX_ORDER_BY_TEMPLATE
                    .replace("{status_rank}", "p.status_rank")
                    .replace("{order_column}", "lad.usd_tvl")
                    .replace("{order_direction}", order_direction),
            ),
            CampaignOrderBy::DailyUsdRewards => (
                COMPLEX_ORDER_BY_TEMPLATE
                    .replace("{status_rank}", "status_rank")
                    .replace("{order_column}", "lad.daily_usd_rewards")
                    .replace("{order_direction}", order_direction),
                COMPLEX_ORDER_BY_TEMPLATE
                    .replace("{status_rank}", "p.status_rank")
                    .replace("{order_column}", "lad.daily_usd_rewards")
                    .replace("{order_direction}", order_direction),
            ),
            CampaignOrderBy::From => {
                let shared = format!("c.\"from\" {order_direction}");
                (shared.clone(), shared)
            }
        };

        let limit = page_size;
        let offset = page_index * page_size;
        params.push((&limit, Type::INT4));
        params.push((&offset, Type::INT4));

        let data_query = format!(
            "WITH latest_distributable_usd_prices AS (
                SELECT DISTINCT ON (distributable_id)
                    distributable_id,
                    usd_price
                FROM distributable_usd_prices
                ORDER BY distributable_id, inserted_at DESC
            ),
            latest_api_datas AS (
                SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                    chain_type,
                    chain_id,
                    campaign_id,
                    apr,
                    usd_tvl,
                    daily_usd_rewards
                FROM api_data
                ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
            ),
            campaigns_page AS (
                SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.\"from\",
                    c.\"to\",
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.apr END AS apr,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_usd_rewards END AS daily_usd_rewards,
                    CASE
                        WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                        WHEN c.\"from\" > NOW() THEN 2
                        ELSE 3
                    END AS status_rank,
                    COUNT(*) OVER() AS total_items
                FROM campaigns c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN latest_api_datas lad ON c.chain_type = lad.chain_type
                    AND c.chain_id = lad.chain_id
                    AND c.id = lad.campaign_id
                WHERE {where_clause}
                GROUP BY
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.\"from\",
                    c.\"to\",
                    lad.apr,
                    lad.usd_tvl,
                    lad.daily_usd_rewards
                ORDER BY {inner_order_clause}
                LIMIT ${} OFFSET ${}
            )
            SELECT
                p.total_items,
                c.chain_type,
                c.chain_id,
                c.id,
                c.\"from\",
                c.\"to\",
                c.created_at,
                c.updated_at,
                c.snapshotted_at,
                t.body AS target,
                d.asset AS distributable_asset,
                d.amount AS distributable_amount,
                ldup.usd_price AS distributable_usd_price,
                lad.apr,
                lad.usd_tvl,
                lad.daily_usd_rewards,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement,
                p.status_rank
            FROM campaigns_page p
                JOIN campaigns c ON c.chain_type = p.chain_type
                    AND c.chain_id = p.chain_id
                    AND c.id = p.id
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN latest_api_datas lad ON c.chain_type = lad.chain_type
                    AND c.chain_id = lad.chain_id
                    AND c.id = lad.campaign_id
                LEFT JOIN latest_distributable_usd_prices ldup ON d.id = ldup.distributable_id
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            ORDER BY {outer_order_clause}",
            params.len() - 1,
            params.len(),
        );

        let rows = self
            .0
            .get()
            .await?
            .query_typed(&data_query, &params)
            .await?;

        let total_items: i64 = rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        let campaigns = sorted_campaigns_from_rows(rows)?;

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
                ),
                latest_distributable_usd_prices AS (
                    SELECT DISTINCT ON (distributable_id)
                        distributable_id,
                        usd_price
                    FROM distributable_usd_prices
                    WHERE chain_type = $1
                        AND chain_id = $2
                        AND campaign_id = $3
                    ORDER BY distributable_id, inserted_at DESC
                ),
                latest_api_datas AS (
                    SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                        chain_type,
                        chain_id,
                        campaign_id,
                        apr,
                        usd_tvl,
                        daily_usd_rewards
                    FROM api_data
                    WHERE chain_type = $1
                        AND chain_id = $2
                        AND campaign_id = $3
                    ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
                )
                SELECT 
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.\"from\",
                    c.\"to\",
                    c.created_at,
                    c.updated_at,
                    c.snapshotted_at,
                    t.body AS target,
                    d.asset AS distributable_asset,
                    d.amount AS distributable_amount,
                    ldup.usd_price AS distributable_usd_price,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.apr END AS apr,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_usd_rewards END AS daily_usd_rewards,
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
                    LEFT JOIN latest_api_datas lad ON c.chain_type = lad.chain_type
                        AND c.chain_id = lad.chain_id
                        AND c.id = lad.campaign_id
                    LEFT JOIN latest_distributable_usd_prices ldup ON TRUE
                    LEFT JOIN latest_api_datas lad ON TRUE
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

        sorted_campaigns_from_rows(rows)?
            .into_iter()
            .next()
            .with_context(|| format!("Campaign with id {id} in chain with type {chain_type} and id {chain_id} not found"))
    }
}

pub fn sorted_campaigns_from_rows(rows: Vec<Row>) -> anyhow::Result<Vec<Campaign>> {
    let mut campaigns: Vec<Campaign> = vec![];

    for row in rows.into_iter() {
        let chain_type: ChainType = row.try_get("chain_type")?;
        let chain_id: i32 = row.try_get("chain_id")?;
        let id = row.try_get("id")?;

        let priced_distributable = PricedDistributable {
            asset: row.try_get("distributable_asset")?,
            amount: row.try_get("distributable_amount")?,
            usd_price: row.try_get("distributable_usd_price")?,
        };

        let is_new = campaigns
            .last()
            .map(|last| last.chain_type != chain_type || last.chain_id != chain_id || last.id != id)
            .unwrap_or(true);

        if is_new {
            let target: CampaignTarget = row.try_get("target")?;

            let specification: Option<metrom_commons::types::specification::Specification> =
                row.try_get("specification")?;

            let kpi_measurement: Option<f64> = row.try_get("kpi_measurement")?;

            let apr: Option<f64> = row.try_get("apr")?;

            campaigns.push(Campaign {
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
                specification: specification.map(|specification| SpecificationWithKpiMeasurement {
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
                }),
            });
        } else {
            // The points table is in a 1:1 relationship with the campaigns table,
            // so if we arrive here it must be that we're dealing with a rewards
            // campaign, as it means that multiple rows for a single campaign id were
            // returned from the database (due to the join with the distributables table).
            // That's why we throw if an address is present in the distributable, as that
            // indicates a rewards distributable, which we don't expect here.
            priced_distributable.asset.with_context(|| {
                format!("Multiple rows returned for points campaign with id {id}")
            })?;
            campaigns
                .last_mut()
                .unwrap()
                .distributables
                .push(priced_distributable);
        }
    }

    Ok(campaigns)
}
