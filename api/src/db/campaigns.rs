use std::{fmt::Write, str::FromStr};

use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    amm::Amm,
    amm_pool_id::AmmPoolId,
    campaign_target::{AmmPoolLiquidityTarget, CampaignTarget, GmxV1Target, LiquityV2Target},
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

#[derive(Serialize, Deserialize, Debug, ToSchema, PartialEq, Eq, Hash, Clone, Copy)]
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

#[derive(Serialize, Deserialize, Debug, Clone, Copy, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignOrderBy {
    Apr,
    UsdTvl,
    From,
    DailyUsdRewards,
    DailyPointsPer1k,
}

#[derive(Serialize, Deserialize, Debug, ToSchema, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
#[schema(rename_all = "kebab-case")]
pub enum CampaignType {
    Rewards,
    Points,
}

#[derive(Debug, Default, Clone)]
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

pub struct Reward {
    pub asset: Address,
    pub amount: U256,
    pub usd_price: Option<f64>,
}

pub struct Rewards {
    pub daily_usd: Option<f64>,
    pub assets: Vec<Reward>,
}

pub struct FixedPoints {
    pub daily_per_1k: Option<f64>,
    pub amount: U256,
}

pub struct DynamicPoints {
    pub daily_per_1k: Option<f64>,
    pub distribution_interval_seconds: i32,
    pub multiplier: f64,
}

pub enum Distributables {
    Rewards(Rewards),
    FixedPoints(FixedPoints),
    DynamicPoints(DynamicPoints),
}

pub enum ExtendedCampaignTarget {
    Base(CampaignTarget),
    AmmPoolNetSwapVolume {
        pool_id: AmmPoolId,
        token_address: Address,
    },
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
    pub target: ExtendedCampaignTarget,
    pub distributables: Distributables,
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
        let mut campaigns = self
            .get_metronome_campaigns(
                page_index,
                page_size,
                r#type,
                order_by,
                order_direction_asc,
                filters.clone(),
            )
            .await
            .context("Could not fetch campaigns from the metronome database")?;

        if let CampaignType::Points = r#type {
            let points_distributor_campaigns = self
                .get_points_distributor_campaigns(
                    page_index,
                    page_size,
                    order_by,
                    order_direction_asc,
                    filters,
                )
                .await
                .context("Could not fetch campaigns from the points distributor database")?;

            campaigns = merge_point_campaigns(
                campaigns,
                points_distributor_campaigns,
                page_size,
                order_by,
                order_direction_asc,
            );
        }

        Ok(campaigns)
    }

    async fn get_metronome_campaigns(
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
                " AND lad.usd_tvl BETWEEN ${} AND ${}",
                params.len() + 1,
                params.len() + 2
            )
            .unwrap();
            params.push((&tvl_range.0, Type::FLOAT8));
            params.push((&tvl_range.1, Type::FLOAT8));
        }

        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        let order_clause = match order_by {
            CampaignOrderBy::Apr => format!(
                "cs.status ASC,
                CASE WHEN cs.status = 1 THEN lad.apr END {order_direction} NULLS LAST,
                CASE WHEN cs.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cs.status = 3 THEN c.\"to\" END DESC"
            ),
            CampaignOrderBy::DailyPointsPer1k => format!(
                "cs.status ASC,
                CASE WHEN cs.status = 1 THEN lad.daily_points_per_1k END {order_direction} NULLS LAST,
                CASE WHEN cs.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cs.status = 3 THEN c.\"to\" END DESC"
            ),
            CampaignOrderBy::UsdTvl => format!(
                "cs.status ASC,
                CASE WHEN cs.status = 1 THEN lad.usd_tvl END {order_direction} NULLS LAST,
                CASE WHEN cs.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cs.status = 3 THEN c.\"to\" END DESC"
            ),
            CampaignOrderBy::DailyUsdRewards => format!(
                "cs.status ASC,
                CASE WHEN cs.status = 1 THEN lad.daily_usd_rewards END {order_direction} NULLS LAST,
                CASE WHEN cs.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cs.status = 3 THEN c.\"to\" END DESC"
            ),
            CampaignOrderBy::From => {
                format!("c.\"from\" {order_direction}")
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
                    daily_usd_rewards,
                    daily_points_per_1k
                FROM api_data
                ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
            ),
            campaigns_statuses AS (
                SELECT
                    chain_type,
                    chain_id,
                    id,
                    CASE
                        WHEN \"from\" <= NOW() AND \"to\" >= NOW() THEN 1
                        WHEN \"from\" > NOW() THEN 2
                        ELSE 3
                    END AS status
                FROM campaigns
            ),
            campaigns_page AS (
                SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.\"from\",
                    c.\"to\",
                    c.created_at,
                    c.updated_at,
                    c.snapshotted_at,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.apr END AS apr,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_usd_rewards END AS daily_usd_rewards,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_points_per_1k END AS daily_points_per_1k,
                    cs.status,
                    ROW_NUMBER() OVER(ORDER BY {order_clause}) AS row_index,
                    COUNT(*) OVER() AS total_items
                FROM campaigns c
                    JOIN campaigns_statuses cs ON c.chain_type = cs.chain_type
                        AND c.chain_id = cs.chain_id
                        AND c.id = cs.id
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
                    lad.daily_usd_rewards,
                    lad.daily_points_per_1k,
                    cs.status
                ORDER BY {order_clause}
                LIMIT ${} OFFSET ${}
            )
            SELECT
                c.total_items,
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
                c.apr,
                c.usd_tvl,
                c.daily_usd_rewards,
                c.daily_points_per_1k,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns_page c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN latest_distributable_usd_prices ldup ON d.id = ldup.distributable_id
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            ORDER BY c.row_index",
            params.len() - 1,
            params.len(),
        );

        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(&data_query, &params)
            .await
            .context("Could not fetch paginated metronome campaigns")?;

        let total_items: i64 = rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        let campaigns = sorted_metronome_campaigns_from_rows(rows)?;

        Ok(PaginatedCampaigns {
            total_items,
            campaigns,
        })
    }

    async fn get_points_distributor_campaigns(
        &self,
        page_index: i32,
        page_size: i32,
        order_by: CampaignOrderBy,
        order_direction_asc: bool,
        filters: CampaignFilters,
    ) -> anyhow::Result<PaginatedCampaigns> {
        let mut where_clause: String = "TRUE".into();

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

        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        let order_clause = match order_by {
            CampaignOrderBy::DailyPointsPer1k => format!(
                "cd.status ASC,
                CASE WHEN cd.status = 1 THEN cd.daily_points_per_1k END {order_direction} NULLS LAST,
                CASE WHEN cd.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cd.status = 3 THEN c.\"to\" END DESC"
            ),
            CampaignOrderBy::UsdTvl => format!(
                "cd.status ASC,
                CASE WHEN cd.status = 1 THEN lad.usd_tvl END {order_direction} NULLS LAST,
                CASE WHEN cd.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cd.status = 3 THEN c.\"to\" END DESC"
            ),
            CampaignOrderBy::Apr | CampaignOrderBy::DailyUsdRewards | CampaignOrderBy::From => {
                format!("c.\"from\" {order_direction}")
            }
        };

        if let Some(ref protocols) = filters.protocols {
            write!(where_clause, " AND c.brand = ANY(${})", params.len() + 1).unwrap();
            params.push((protocols, Type::VARCHAR_ARRAY));
        }

        if let Some(ref tvl_range) = filters.tvl_range {
            write!(
                where_clause,
                " AND lad.usd_tvl BETWEEN ${} AND ${}",
                params.len() + 1,
                params.len() + 2
            )
            .unwrap();
            params.push((&tvl_range.0, Type::FLOAT8));
            params.push((&tvl_range.1, Type::FLOAT8));
        }

        let limit = page_size;
        let offset = page_index * page_size;
        params.push((&limit, Type::INT4));
        params.push((&offset, Type::INT4));

        let data_query = format!(
            "WITH latest_api_datas AS (
                SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                    chain_type,
                    chain_id,
                    campaign_id,
                    usd_tvl
                FROM api_datas
                ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
            ),
            campaigns_data AS (
                SELECT
                    chain_type,
                    chain_id,
                    id,
                    CASE
                        WHEN \"from\" <= NOW() AND \"to\" >= NOW() THEN 1
                        WHEN \"from\" > NOW() THEN 2
                        ELSE 3
                    END AS status,
                    (86400.0 / interval_seconds * multiplier * 1000.0) AS daily_points_per_1k
                FROM campaigns
            )
            SELECT
                c.chain_type,
                c.chain_id,
                c.id,
                c.brand,
                c.\"from\",
                c.\"to\",
                c.updated_at,
                c.interval_seconds,
                c.multiplier,
                CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                CASE WHEN c.\"to\" < NOW() THEN NULL ELSE cd.daily_points_per_1k END AS daily_points_per_1k,
                cd.status,
                alt.dex AS alt_dex,
                alt.amm AS alt_amm,
                alt.pool_id AS alt_pool_id,
                alt.weight_target_token AS alt_weight_target_token,
                alt.weight_target_token0 AS alt_weight_target_token0,
                alt.price_range_from AS alt_price_from,
                alt.price_range_to AS alt_price_to,
                ansvt.pool_id AS ansvt_pool_id,
                ansvt.token_address AS ansvt_token_address,
                gv1lt.brand AS gv1lt_brand,
                lv2dt.collateral_address AS lv2dt_collateral_address,
                lv2st.collateral_address AS lv2st_collateral_address,
                COUNT(*) OVER() AS total_items
            FROM campaigns c
                JOIN campaigns_data cd ON c.chain_type = cd.chain_type
                    AND c.chain_id = cd.chain_id
                    AND c.id = cd.id
                LEFT JOIN amm_pool_liquidity_targets alt ON c.chain_type = alt.chain_type
                    AND c.chain_id = alt.chain_id
                    AND c.id = alt.campaign_id
                LEFT JOIN amm_pool_net_swap_volume_targets ansvt ON c.chain_type = ansvt.chain_type
                    AND c.chain_id = ansvt.chain_id
                    AND c.id = ansvt.campaign_id
                LEFT JOIN gmx_v1_liquidity_targets gv1lt ON c.chain_type = gv1lt.chain_type
                    AND c.chain_id = gv1lt.chain_id
                    AND c.id = gv1lt.campaign_id
                LEFT JOIN liquity_v2_debt_targets lv2dt ON c.chain_type = lv2dt.chain_type
                    AND c.chain_id = lv2dt.chain_id
                    AND c.id = lv2dt.campaign_id
                LEFT JOIN liquity_v2_stability_pool_targets lv2st ON c.chain_type = lv2st.chain_type
                    AND c.chain_id = lv2st.chain_id
                    AND c.id = lv2st.campaign_id
                LEFT JOIN latest_api_datas lad ON c.chain_type = lad.chain_type
                    AND c.chain_id = lad.chain_id
                    AND c.id = lad.campaign_id
            WHERE {where_clause}
            ORDER BY {order_clause}
            LIMIT ${} OFFSET ${}",
            params.len() - 1,
            params.len(),
        );

        let rows = self
            .points_distributor
            .get()
            .await?
            .query_typed(&data_query, &params)
            .await
            .context("Could not fetch paginated points distributor campaigns")?;

        let total_items: i64 = rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        let campaigns = sorted_points_distributor_campaigns_from_rows(rows)?;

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
        if let Some(campaign) = self.get_metronome_campaign_by_id(chain_type, chain_id, id)
            .await
            .with_context(|| format!("Could not fetch campaign with id {id} in chain with type {chain_type} and id {chain_id}, looking in the metronome database"))? {
            Ok(campaign)
        } else {
            self.get_points_distributor_campaign_by_id(chain_type, chain_id, id)
                .await
                .with_context(|| format!("Could not fetch campaign with id {id} in chain with type {chain_type} and id {chain_id}, looking in the points distributor database"))?
                .with_context(|| format!("Campaign with id {id} in chain with type {chain_type} and id {chain_id} not found"))
        }
    }

    async fn get_metronome_campaign_by_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: B256,
    ) -> anyhow::Result<Option<Campaign>> {
        let rows = self
            .metronome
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
                    LEFT JOIN latest_api_datas lad ON TRUE
                    LEFT JOIN latest_distributable_usd_prices ldup ON TRUE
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

        Ok(sorted_metronome_campaigns_from_rows(rows)?
            .into_iter()
            .next())
    }

    async fn get_points_distributor_campaign_by_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: B256,
    ) -> anyhow::Result<Option<Campaign>> {
        let id: U256 = id
            .try_into()
            .with_context(|| format!("Could not convert bytes {} to U256", id))?;
        let id: i32 = id
            .try_into()
            .with_context(|| format!("Could not convert U256 {} to i32", id))?;

        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(
                "WITH latest_api_datas AS (
                    SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                        chain_type,
                        chain_id,
                        campaign_id,
                        usd_tvl
                    FROM api_datas
                    ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
                ),
                SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.brand,
                    c.\"from\",
                    c.\"to\",
                    c.updated_at,
                    c.interval_seconds,
                    c.multiplier,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                    CASE
                        WHEN c.\"to\" < NOW() THEN NULL
                        ELSE (86400.0 / interval_seconds * multiplier * 1000.0) AS daily_points_per_1k
                    END AS daily_points_per_1k,
                    alt.dex AS alt_dex,
                    alt.amm AS alt_amm,
                    alt.pool_id AS alt_pool_id,
                    alt.weight_target_token AS alt_weight_target_token,
                    alt.weight_target_token0 AS alt_weight_target_token0,
                    alt.price_range_from AS alt_price_from,
                    alt.price_range_to AS alt_price_to,
                    ansvt.pool_id AS ansvt_pool_id,
                    ansvt.token_address AS ansvt_token_address,
                    gv1lt.brand AS gv1lt_brand,
                    lv2dt.collateral_address AS lv2dt_collateral_address,
                    lv2st.collateral_address AS lv2st_collateral_address
                FROM campaigns c
                    LEFT JOIN amm_pool_liquidity_targets alt ON c.chain_type = alt.chain_type
                        AND c.chain_id = alt.chain_id
                        AND c.id = alt.campaign_id
                    LEFT JOIN amm_pool_net_swap_volume_targets ansvt ON c.chain_type = ansvt.chain_type
                        AND c.chain_id = ansvt.chain_id
                        AND c.id = ansvt.campaign_id
                    LEFT JOIN gmx_v1_liquidity_targets gv1lt ON c.chain_type = gv1lt.chain_type
                        AND c.chain_id = gv1lt.chain_id
                        AND c.id = gv1lt.campaign_id
                    LEFT JOIN liquity_v2_debt_targets lv2dt ON c.chain_type = lv2dt.chain_type
                        AND c.chain_id = lv2dt.chain_id
                        AND c.id = lv2dt.campaign_id
                    LEFT JOIN liquity_v2_stability_pool_targets lv2st ON c.chain_type = lv2st.chain_type
                        AND c.chain_id = lv2st.chain_id
                        AND c.id = lv2st.campaign_id
                    LEFT JOIN latest_api_datas lad ON c.chain_type = lad.chain_type
                        AND c.chain_id = lad.chain_id
                        AND c.id = lad.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&id, Type::INT4),
                ],
            )
            .await?;

        Ok(sorted_points_distributor_campaigns_from_rows(rows)?
            .into_iter()
            .next())
    }
}

pub fn sorted_metronome_campaigns_from_rows(rows: Vec<Row>) -> anyhow::Result<Vec<Campaign>> {
    let mut campaigns: Vec<Campaign> = vec![];

    for row in rows.into_iter() {
        let chain_type: ChainType = row.try_get("chain_type")?;
        let chain_id: i32 = row.try_get("chain_id")?;
        let id = row.try_get("id")?;

        let is_new = campaigns
            .last()
            .map(|last| last.chain_type != chain_type || last.chain_id != chain_id || last.id != id)
            .unwrap_or(true);

        if is_new {
            let distributables = if let Some(asset) = row.try_get("distributable_asset")? {
                Distributables::Rewards(Rewards {
                    daily_usd: row.try_get("daily_usd_rewards")?,
                    assets: vec![Reward {
                        asset,
                        amount: row.try_get("distributable_amount")?,
                        usd_price: row.try_get("distributable_usd_price")?,
                    }],
                })
            } else if let Some(amount) = row.try_get("distributable_amount")? {
                let daily_per_1k: Option<f64> = row.try_get("daily_points_per_1k")?;
                Distributables::FixedPoints(FixedPoints {
                    daily_per_1k: daily_per_1k.map(|value| (value * 100.0).round() / 100.0), // round to 2 decimals
                    amount,
                })
            } else {
                anyhow::bail!(
                    "Invalid distributable configuration encountered for campaign with id {id} in chain with type {chain_type} and id {chain_id}"
                );
            };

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
                target: ExtendedCampaignTarget::Base(target),
                distributables,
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
            if let Distributables::Rewards(ref mut rewards) =
                campaigns.last_mut().unwrap().distributables
            {
                rewards.assets.push(Reward {
                    asset: row.try_get("distributable_asset")?,
                    amount: row.try_get("distributable_amount")?,
                    usd_price: row.try_get("distributable_usd_price")?,
                });
            } else {
                anyhow::bail!("Multiple rows returned for points campaign with id {id}");
            };
        }
    }

    Ok(campaigns)
}

pub fn sorted_points_distributor_campaigns_from_rows(
    rows: Vec<Row>,
) -> anyhow::Result<Vec<Campaign>> {
    let mut campaigns: Vec<Campaign> = vec![];

    for row in rows.into_iter() {
        let chain_type: ChainType = row.try_get("chain_type")?;
        let chain_id: i32 = row.try_get("chain_id")?;
        let id: i32 = row.try_get("id")?;
        let id: U256 = id.try_into().unwrap();
        let id: B256 = id.try_into().unwrap();
        let brand: String = row.try_get("brand")?;

        // TODO: AMM pool net swap volume target decoding is missing from here, address
        let (target, specification): (
            ExtendedCampaignTarget,
            Option<metrom_commons::types::specification::Specification>,
        ) = if let Some(amm) = row.try_get::<_, Option<Amm>>("alt_amm")? {
            let price_from: Option<i32> = row.try_get("alt_price_from")?;
            let price_to: Option<i32> = row.try_get("alt_price_to")?;
            let price_range = price_from
                .zip(price_to)
                .map(|(from, to)| PriceRange { from, to });

            let weight_target_token_0: Option<bool> = row.try_get("alt_weight_target_token0")?;
            let weighting = weight_target_token_0.map(|token_0| Weighting {
                token0: if token_0 { 1_000_000 } else { 0 },
                token1: if token_0 { 0 } else { 1_000_000 },
                liquidity: 0,
            });

            (
                ExtendedCampaignTarget::Base(CampaignTarget::AmmPoolLiquidity(
                    AmmPoolLiquidityTarget {
                        amm,
                        dex: row.try_get("alt_dex")?,
                        pool: row.try_get("alt_pool_id")?,
                        sqrt_price_x96: None,
                        tick: None,
                    },
                )),
                if price_range.is_some() || weighting.is_some() {
                    Some(metrom_commons::types::specification::Specification {
                        price_range,
                        weighting,
                        ..Default::default()
                    })
                } else {
                    None
                },
            )
        } else if let Some(brand) = row.try_get::<_, Option<String>>("gv1lt_brand")? {
            (
                ExtendedCampaignTarget::Base(CampaignTarget::GmxV1Liquidity(GmxV1Target { brand })),
                None,
            )
        } else if let Some(collateral) =
            row.try_get::<_, Option<Address>>("lv2dt_collateral_address")?
        {
            (
                ExtendedCampaignTarget::Base(CampaignTarget::LiquityV2Debt(LiquityV2Target {
                    brand,
                    collateral,
                })),
                None,
            )
        } else if let Some(collateral) =
            row.try_get::<_, Option<Address>>("lv2st_collateral_address")?
        {
            (
                ExtendedCampaignTarget::Base(CampaignTarget::LiquityV2StabilityPool(
                    LiquityV2Target { brand, collateral },
                )),
                None,
            )
        } else if let Some(pool_id) = row.try_get("ansvt_pool_id")? {
            (
                ExtendedCampaignTarget::AmmPoolNetSwapVolume {
                    pool_id,
                    token_address: row.try_get("ansvt_token_address")?,
                },
                None,
            )
        } else {
            anyhow::bail!(
                "Could not decode target for points distributor campaign with id {id} in chain with type {chain_type} and id {chain_id}"
            )
        };

        let daily_per_1k: Option<f64> = row.try_get("daily_points_per_1k")?;

        campaigns.push(Campaign {
            chain_type,
            chain_id,
            id,
            from: row.try_get("from")?,
            to: row.try_get("to")?,
            created_at: row.try_get("from")?,
            updated_at: row.try_get("updated_at")?,
            snapshotted_at: None,
            target,
            distributables: Distributables::DynamicPoints(DynamicPoints {
                daily_per_1k: daily_per_1k.map(|value| (value * 100.0).round() / 100.0), // round to 2 decimals
                distribution_interval_seconds: row.try_get("interval_seconds")?,
                multiplier: row.try_get("multiplier")?,
            }),
            apr: None,
            usd_tvl: row.try_get("usd_tvl")?,
            specification: specification.map(|specification| SpecificationWithKpiMeasurement {
                blacklist: specification.blacklist,
                whitelist: specification.whitelist,
                price_range: specification.price_range,
                weighting: specification.weighting,
                kpi: None,
            }),
        });
    }

    Ok(campaigns)
}

fn merge_point_campaigns(
    a: PaginatedCampaigns,
    b: PaginatedCampaigns,
    page_size: i32,
    order_by: CampaignOrderBy,
    order_direction_asc: bool,
) -> PaginatedCampaigns {
    let mut campaigns: Vec<Campaign> = a.campaigns.into_iter().chain(b.campaigns).collect();

    campaigns.sort_by(|x, y| {
        use std::cmp::Ordering::*;

        let ordering = match order_by {
            CampaignOrderBy::UsdTvl => x.usd_tvl.partial_cmp(&y.usd_tvl).unwrap_or(Equal),
            CampaignOrderBy::From => x.from.cmp(&y.from),
            CampaignOrderBy::DailyPointsPer1k => {
                let x_daily_points_per_1k = match x.distributables {
                    Distributables::Rewards(_) => None,
                    Distributables::FixedPoints(ref points) => points.daily_per_1k,
                    Distributables::DynamicPoints(ref points) => points.daily_per_1k,
                };

                let y_daily_points_per_1k = match y.distributables {
                    Distributables::Rewards(_) => None,
                    Distributables::FixedPoints(ref points) => points.daily_per_1k,
                    Distributables::DynamicPoints(ref points) => points.daily_per_1k,
                };

                x_daily_points_per_1k
                    .partial_cmp(&y_daily_points_per_1k)
                    .unwrap_or(Equal)
            }
            _ => Equal,
        };

        if order_direction_asc {
            ordering
        } else {
            ordering.reverse()
        }
    });

    let total_items = (a.total_items + b.total_items) as i64;
    let campaigns = campaigns.into_iter().take(page_size as usize).collect();

    PaginatedCampaigns {
        total_items,
        campaigns,
    }
}
