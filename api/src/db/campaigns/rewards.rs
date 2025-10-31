use std::fmt::Write;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio_postgres::types::{ToSql, Type};
use utoipa::ToSchema;

use crate::db::{
    Db,
    campaigns::{
        BaseCampaignsOrderBy, CampaignFilters, CampaignStatus, PaginatedCampaigns,
        sorted_metronome_campaigns_from_rows,
    },
};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RewardCampaignsOrderBy {
    Base(BaseCampaignsOrderBy),
    Apr,
    DailyUsdRewards,
}

impl Db {
    pub async fn get_reward_campaigns(
        &self,
        page_index: i32,
        page_size: i32,
        order_by: RewardCampaignsOrderBy,
        order_direction_asc: bool,
        filters: CampaignFilters,
    ) -> anyhow::Result<PaginatedCampaigns> {
        let mut where_clause: String = "c.valid = TRUE AND cd.is_points IS FALSE".into();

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
            RewardCampaignsOrderBy::Base(order_by) => match order_by {
                BaseCampaignsOrderBy::From => {
                    format!("c.\"from\" {order_direction}")
                }
                BaseCampaignsOrderBy::UsdTvl => format!(
                    "cd.status ASC,
                    CASE WHEN cd.status = 1 THEN lad.usd_tvl END {order_direction} NULLS LAST,
                    CASE WHEN cd.status = 2 THEN c.\"from\" END ASC,
                    CASE WHEN cd.status = 3 THEN c.\"to\" END DESC"
                ),
            },
            RewardCampaignsOrderBy::Apr => format!(
                "cd.status ASC,
                CASE WHEN cd.status = 1 THEN lad.apr END {order_direction} NULLS LAST,
                CASE WHEN cd.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cd.status = 3 THEN c.\"to\" END DESC"
            ),
            RewardCampaignsOrderBy::DailyUsdRewards => format!(
                "cd.status ASC,
                CASE WHEN cd.status = 1 THEN lad.daily_usd_rewards END {order_direction} NULLS LAST,
                CASE WHEN cd.status = 2 THEN c.\"from\" END ASC,
                CASE WHEN cd.status = 3 THEN c.\"to\" END DESC"
            ),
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
            campaigns_data AS (
                SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    CASE
                        WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                        WHEN c.\"from\" > NOW() THEN 2
                        ELSE 3
                    END AS status,
                    (
                        SELECT (COUNT(*) = 1 AND COUNT(asset) = 0)
                        FROM distributables d
                        WHERE d.chain_type = c.chain_type
                            AND d.chain_id = c.chain_id
                            AND d.campaign_id = c.id
                    ) AS is_points
                FROM campaigns c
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
                    t.body AS target,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.apr END AS apr,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_usd_rewards END AS daily_usd_rewards,
                    cd.status,
                    ROW_NUMBER() OVER (ORDER BY {order_clause}) AS index,
                    COUNT(*) OVER() AS total_items
                FROM campaigns c
                    JOIN campaigns_data cd ON c.chain_type = cd.chain_type
                        AND c.chain_id = cd.chain_id
                        AND c.id = cd.id
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    LEFT JOIN latest_api_datas lad ON c.chain_type = lad.chain_type
                        AND c.chain_id = lad.chain_id
                        AND c.id = lad.campaign_id
                WHERE {where_clause}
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
                c.target,
                d.asset AS distributable_asset,
                d.amount AS distributable_amount,
                ldup.usd_price AS distributable_usd_price,
                c.apr,
                c.usd_tvl,
                c.daily_usd_rewards,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns_page c
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN latest_distributable_usd_prices ldup ON d.id = ldup.distributable_id
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            ORDER BY c.index",
            params.len() - 1,
            params.len(),
        );

        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(&data_query, &params)
            .await
            .context("Could not fetch paginated Metronome reward campaigns")?;

        let total_items: i64 = rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        let campaigns = sorted_metronome_campaigns_from_rows(rows)?;

        Ok(PaginatedCampaigns {
            total_items,
            campaigns,
        })
    }
}
