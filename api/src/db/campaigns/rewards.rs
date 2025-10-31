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
        let mut where_clause: String = "c.valid = TRUE AND c.points IS FALSE".into();

        let mut count_params: Vec<(&(dyn ToSql + Sync), Type)> = vec![];

        if let Some(ref chain_types) = filters.chain_types {
            write!(
                where_clause,
                " AND c.chain_type = ANY(${})",
                count_params.len() + 1
            )
            .unwrap();
            count_params.push((chain_types, Type::VARCHAR_ARRAY));
        }

        if let Some(ref chain_ids) = filters.chain_ids {
            write!(
                where_clause,
                " AND c.chain_id = ANY(${})",
                count_params.len() + 1
            )
            .unwrap();
            count_params.push((chain_ids, Type::INT4_ARRAY));
        }

        if let Some(ref protocols) = filters.protocols {
            write!(
                where_clause,
                " AND COALESCE(t.body->>'dex', t.body->>'brand', t.body->>'bridge_brand') = ANY(${})",
                count_params.len() + 1
            ).unwrap();
            count_params.push((protocols, Type::VARCHAR_ARRAY));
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
                count_params.len() + 1,
                count_params.len() + 2
            )
            .unwrap();
            count_params.push((&tvl_range.0, Type::FLOAT8));
            count_params.push((&tvl_range.1, Type::FLOAT8));
        }

        let count_query = format!(
            "SELECT
                COUNT(*) as total_items
            FROM campaigns c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                LEFT JOIN LATERAL (
                    SELECT apr, usd_tvl, daily_usd_rewards
                    FROM api_data
                    WHERE chain_type = c.chain_type
                        AND chain_id = c.chain_id
                        AND campaign_id = c.id
                    ORDER BY inserted_at DESC
                    LIMIT 1
                ) lad ON TRUE
            WHERE {where_clause}"
        );

        let mut data_params = count_params.clone();

        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        let order_clause = match order_by {
            RewardCampaignsOrderBy::Base(order_by) => match order_by {
                BaseCampaignsOrderBy::From => {
                    format!("c.\"from\" {order_direction}")
                }
                BaseCampaignsOrderBy::UsdTvl => format!(
                    "CASE
                        WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                        WHEN c.\"from\" > NOW() THEN 2
                        ELSE 3
                    END ASC,
                    CASE
                        WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.usd_tvl
                        ELSE NULL
                    END {order_direction} NULLS LAST,
                    CASE
                        WHEN c.\"from\" > NOW() THEN c.\"from\"
                        ELSE NULL
                    END ASC NULLS LAST,
                    CASE
                        WHEN c.\"to\" < NOW() THEN c.\"to\"
                        ELSE NULL
                    END DESC NULLS LAST"
                )
            },
            RewardCampaignsOrderBy::Apr => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.apr
                    ELSE NULL
                END {order_direction} NULLS LAST,
                CASE
                    WHEN c.\"from\" > NOW() THEN c.\"from\"
                    ELSE NULL
                END ASC NULLS LAST,
                CASE
                    WHEN c.\"to\" < NOW() THEN c.\"to\"
                    ELSE NULL
                END DESC NULLS LAST"
            ),
            RewardCampaignsOrderBy::DailyUsdRewards => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.daily_usd_rewards
                    ELSE NULL
                END {order_direction} NULLS LAST,
                CASE
                    WHEN c.\"from\" > NOW() THEN c.\"from\"
                    ELSE NULL
                END ASC NULLS LAST,
                CASE
                    WHEN c.\"to\" < NOW() THEN c.\"to\"
                    ELSE NULL
                END DESC NULLS LAST"
            ),
        };

        let limit = page_size;
        let offset = page_index * page_size;
        data_params.push((&limit, Type::INT4));
        data_params.push((&offset, Type::INT4));

        let data_query = format!(
            "WITH campaigns_page AS (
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
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_usd_rewards END AS daily_usd_rewards
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    LEFT JOIN LATERAL (
                        SELECT apr, usd_tvl, daily_usd_rewards
                        FROM api_data
                        WHERE chain_type = c.chain_type
                            AND chain_id = c.chain_id
                            AND campaign_id = c.id
                        ORDER BY inserted_at DESC
                        LIMIT 1
                    ) lad ON TRUE
                WHERE {where_clause}
                ORDER BY {order_clause}
                LIMIT ${} OFFSET ${}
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
                LEFT JOIN LATERAL (
                    SELECT usd_price
                    FROM distributable_usd_prices
                    WHERE distributable_id = d.id
                    ORDER BY inserted_at DESC
                    LIMIT 1
                ) ldup ON TRUE
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id",
            data_params.len() - 1,
            data_params.len(),
        );

        let connection = self.metronome.get().await?;

        let (count_rows, data_rows) = try_join!(
            connection.query_typed(&count_query, &count_params),
            connection.query_typed(&data_query, &data_params)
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
