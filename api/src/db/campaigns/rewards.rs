use std::fmt::Write;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio::try_join;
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
        let mut where_clause: String = "c.valid = TRUE AND c.points = FALSE".into();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![];

        if let Some(ref ids) = filters.ids {
            write!(where_clause, " AND c.id = ANY(${})", params.len() + 1).unwrap();
            params.push((ids, Type::BYTEA_ARRAY));
        }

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
                    CampaignStatus::Upcoming => or_chain.push("\"from\" > NOW()"),
                    CampaignStatus::Active => {
                        or_chain.push("\"from\" <= NOW() AND \"to\" >= NOW()")
                    }
                    CampaignStatus::Expired => or_chain.push("\"to\" < NOW()"),
                }
            }
            write!(where_clause, " AND ({})", or_chain.join(" OR ")).unwrap();
        }

        if let Some(ref tvl_range) = filters.tvl_range {
            write!(
                where_clause,
                " AND lad_tvl.usd_tvl BETWEEN ${} AND ${}",
                params.len() + 1,
                params.len() + 2
            )
            .unwrap();
            params.push((&tvl_range.0, Type::FLOAT8));
            params.push((&tvl_range.1, Type::FLOAT8));
        }

        let count_query = format!(
            "SELECT COUNT(*) as total_items
            FROM (
                SELECT 1
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    LEFT JOIN LATERAL (
                        SELECT ad.apr, ad.usd_tvl, ad.daily_usd_rewards
                        FROM api_data ad
                            JOIN campaign_targets ct ON ad.chain_type = ct.chain_type
                                AND ad.chain_id = ct.chain_id
                                AND ad.campaign_id = ct.campaign_id
                        WHERE ct.group_key = t.group_key
                        ORDER BY ad.inserted_at DESC
                        LIMIT 1
                    ) lad ON TRUE
                WHERE {where_clause}
                GROUP BY
                    c.chain_type,
                    c.chain_id,
                    t.group_key,
                    lad.usd_tvl
            ) g"
        );

        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        let order_clause = match order_by {
            RewardCampaignsOrderBy::Base(BaseCampaignsOrderBy::From) => {
                format!("MIN(c.\"from\") {order_direction}")
            }
            RewardCampaignsOrderBy::Base(BaseCampaignsOrderBy::UsdTvl) => format!(
                "CASE
                    WHEN MIN(c.\"from\") <= NOW() AND MAX(c.\"to\") >= NOW() THEN 1
                    WHEN MIN(c.\"from\") > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN MIN(c.\"from\") <= NOW() AND MAX(c.\"to\") >= NOW() THEN lad_tvl.tvl END {order_direction} NULLS LAST,
                CASE WHEN MIN(c.\"from\") > NOW() THEN MIN(c.\"from\") END ASC NULLS LAST,
                CASE WHEN MAX(c.\"to\") < NOW() THEN MAX(c.\"to\") END DESC NULLS LAST,
                id DESC"
            ),
            RewardCampaignsOrderBy::Apr => format!(
                "CASE
                    WHEN MIN(c.\"from\") <= NOW() AND MAX(c.\"to\") >= NOW() THEN 1
                    WHEN MIN(c.\"from\") > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN MIN(c.\"from\") <= NOW() AND MAX(c.\"to\") >= NOW() THEN SUM(lad_rewards.apr) END {order_direction} NULLS LAST,
                CASE WHEN MIN(c.\"from\") > NOW() THEN MIN(c.\"from\") END ASC NULLS LAST,
                CASE WHEN MAX(c.\"to\") < NOW() THEN MAX(c.\"to\") END DESC NULLS LAST,
                id DESC"
            ),
            RewardCampaignsOrderBy::DailyUsdRewards => format!(
                "CASE
                    WHEN MIN(c.\"from\") <= NOW() AND MAX(c.\"to\") >= NOW() THEN 1
                    WHEN MIN(c.\"from\") > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN MIN(c.\"from\") <= NOW() AND MAX(c.\"to\") >= NOW() THEN SUM(lad_rewards.daily_usd_rewards) END {order_direction} NULLS LAST,
                CASE WHEN MIN(c.\"from\") > NOW() THEN MIN(c.\"from\") END ASC NULLS LAST,
                CASE WHEN MAX(c.\"to\") < NOW() THEN MAX(c.\"to\") END DESC NULLS LAST,
                id DESC"
            ),
        };

        let limit = page_size;
        let offset = page_index * page_size;

        let data_query = format!(
            "WITH campaigns_page AS (
                SELECT
                    c.chain_type,
                    c.chain_id,
                    t.group_key,
                    MIN(c.id) AS id,
                    MIN(c.\"from\") AS \"from\",
                    MAX(c.\"to\") AS \"to\",
                    MIN(c.created_at) AS created_at,
                    MIN(c.updated_at) AS updated_at,
                    MIN(c.snapshotted_at) AS snapshotted_at,
                    CASE WHEN MAX(c.\"to\") < NOW() THEN NULL ELSE SUM(lad_rewards.apr) FILTER (WHERE c.\"to\" >= NOW()) END AS apr,
                    CASE WHEN MAX(c.\"to\") < NOW() THEN NULL ELSE SUM(lad_rewards.daily_usd_rewards) FILTER (WHERE c.\"to\" >= NOW()) END AS daily_usd_rewards,
                    CASE WHEN MAX(c.\"to\") < NOW() THEN NULL ELSE lad_tvl.usd_tvl END AS usd_tvl,
                    COUNT(DISTINCT c.id) AS items_amount,
                    BOOL_OR(s.body->'distribution'->>'type' = 'kpi') AS has_kpi
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    LEFT JOIN specifications s ON c.chain_type = s.chain_type
                        AND c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                    LEFT JOIN LATERAL (
                        SELECT ad.apr, ad.daily_usd_rewards
                            FROM api_data ad
                        WHERE ad.chain_type = c.chain_type
                            AND ad.chain_id = c.chain_id
                            AND ad.campaign_id = c.id
                        ORDER BY ad.inserted_at DESC
                        LIMIT 1
                    ) lad_rewards ON TRUE
                    LEFT JOIN LATERAL (
                        SELECT ad.usd_tvl
                            FROM api_data ad JOIN campaign_targets ct ON ad.chain_type = ct.chain_type
                                AND ad.chain_id = ct.chain_id
                                AND ad.campaign_id = ct.campaign_id
                        WHERE ct.group_key = t.group_key
                        ORDER BY ad.inserted_at DESC
                        LIMIT 1
                    ) lad_tvl ON TRUE
                WHERE {where_clause}
                GROUP BY
                    c.chain_type,
                    c.chain_id,
                    t.group_key,
                    lad_tvl.usd_tvl
                ORDER BY {order_clause}
                LIMIT {limit}
                OFFSET {offset}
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
                c.group_key AS \"target\",
                d.asset AS distributable_asset,
                d.amount AS distributable_amount,
                d.remaining AS distributable_remaining,
                ldup.usd_price AS distributable_usd_price,
                c.apr,
                c.usd_tvl,
                c.daily_usd_rewards,
                c.items_amount,
                c.has_kpi,
                NULL::DOUBLE PRECISION AS daily_points_per_1k,
                NULL::DOUBLE PRECISION AS kpi_measurement,
                NULL::INT AS distinct_accounts_with_claims,
                NULL::JSONB AS specification
            FROM campaigns_page c
                LEFT JOIN LATERAL (
                    SELECT
                        d.chain_type,
                        d.chain_id,
                        d.asset,
                        SUM(d.amount) AS amount,
                        SUM(d.remaining) AS remaining
                    FROM distributables d
                        JOIN campaign_targets ct ON d.chain_type = ct.chain_type
                            AND d.chain_id = ct.chain_id
                            AND d.campaign_id = ct.campaign_id
                    WHERE ct.group_key = c.group_key
                    GROUP BY
                        d.chain_type,
                        d.chain_id,
                        d.asset
                ) d ON TRUE
                LEFT JOIN LATERAL (
                    SELECT usd_price
                    FROM distributable_usd_prices dup
                    JOIN campaign_targets ct
                        ON dup.chain_type = ct.chain_type
                        AND dup.chain_id = ct.chain_id
                        AND dup.campaign_id = ct.campaign_id
                    WHERE ct.group_key = c.group_key
                        AND dup.asset = d.asset
                    ORDER BY inserted_at DESC
                    LIMIT 1
                ) ldup ON TRUE"
        );

        let connection = self.metronome.get().await?;

        let (count_rows, data_rows) = try_join!(
            connection.query_typed(&count_query, &params),
            connection.query_typed(&data_query, &params)
        )
        .context("Could not fetch count/data for Metronome reward campaigns")?;

        let total_items: i64 = count_rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        Ok(PaginatedCampaigns {
            total_items,
            campaigns: sorted_metronome_campaigns_from_rows(data_rows)?,
        })
    }
}
