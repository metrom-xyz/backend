use std::fmt::Write;

use alloy::primitives::B256;
use anyhow::Context;
use metrom_commons::types::chain_type::ChainType;
use serde::{Deserialize, Serialize};
use tokio::try_join;
use tokio_postgres::types::{ToSql, Type};
use utoipa::ToSchema;

use crate::db::{
    Db,
    campaigns::{
        BaseCampaignsOrderBy, Campaign, CampaignFilters, CampaignStatus, ItemCampaign,
        PaginatedData, sorted_metronome_campaigns_from_rows,
        sorted_metronome_item_campaigns_from_rows,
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
    ) -> anyhow::Result<PaginatedData<Campaign>> {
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
                " AND lgt.usd_tvl BETWEEN ${} AND ${}",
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
                        SELECT ad.usd_tvl
                            FROM api_data ad JOIN campaign_targets ct ON ad.chain_type = ct.chain_type
                                AND ad.chain_id = ct.chain_id
                                AND ad.campaign_id = ct.campaign_id
                        WHERE ct.group_key = t.group_key
                        ORDER BY ad.inserted_at DESC
                        LIMIT 1
                    ) lgt ON TRUE
                WHERE {where_clause}
                GROUP BY
                    c.chain_type,
                    c.chain_id,
                    t.group_key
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
                CASE WHEN MIN(c.\"from\") <= NOW() AND MAX(c.\"to\") >= NOW() THEN lgt.usd_tvl END {order_direction} NULLS LAST,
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

        let limit = page_size * (page_index + 1);

        let data_query = format!(
            "WITH latest_group_tvl AS (
                SELECT DISTINCT ON (ct.group_key)
                    ct.group_key,
                    ad.usd_tvl
                FROM campaign_targets ct
                    JOIN api_data ad ON ad.chain_type = ct.chain_type
                        AND ad.chain_id = ct.chain_id
                        AND ad.campaign_id = ct.campaign_id
                ORDER BY ct.group_key, ad.inserted_at DESC
            ),
            campaigns_page AS (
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
                    CASE WHEN MAX(c.\"to\") < NOW() THEN NULL ELSE lgt.usd_tvl END AS usd_tvl,
                    COUNT(DISTINCT c.id) FILTER (WHERE c.\"to\" >= NOW()) AS opportunities_amount,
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
                    LEFT JOIN latest_group_tvl lgt ON t.group_key = lgt.group_key
                WHERE {where_clause}
                GROUP BY
                    c.chain_type,
                    c.chain_id,
                    t.group_key,
                    lgt.usd_tvl
                ORDER BY {order_clause}
                LIMIT {limit}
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
                c.opportunities_amount,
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

        Ok(PaginatedData {
            total_items,
            campaigns: sorted_metronome_campaigns_from_rows(data_rows, true)?,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_reward_campaign_items(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: B256,
        page_index: i32,
        page_size: i32,
        order_by: RewardCampaignsOrderBy,
        order_direction_asc: bool,
        statuses: Option<Vec<CampaignStatus>>,
    ) -> anyhow::Result<PaginatedData<ItemCampaign>> {
        let mut where_clause: String = "c.valid = TRUE AND c.points = FALSE".into();

        let params: Vec<(&(dyn ToSql + Sync), Type)> = vec![
            (&chain_type, Type::VARCHAR),
            (&chain_id, Type::INT4),
            (&id, Type::BYTEA),
        ];

        if let Some(ref statuses) = statuses {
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

        let count_query = format!(
            "WITH group_key_of_campaign AS (
                SELECT group_key
                FROM campaign_targets
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3
            )
            SELECT COUNT(*) AS total_items
            FROM campaigns c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN group_key_of_campaign gk ON gk.group_key = t.group_key
            WHERE {where_clause}"
        );

        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        let order_clause = match order_by {
            RewardCampaignsOrderBy::Base(BaseCampaignsOrderBy::From) => {
                format!("c.\"from\" {order_direction}")
            }
            RewardCampaignsOrderBy::Base(BaseCampaignsOrderBy::UsdTvl) | RewardCampaignsOrderBy::Apr => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.apr END {order_direction} NULLS LAST,
                CASE WHEN c.\"from\" > NOW() THEN c.\"from\" END ASC NULLS LAST,
                CASE WHEN c.\"to\" < NOW() THEN c.\"to\" END DESC NULLS LAST,
                c.id DESC"
            ),
            RewardCampaignsOrderBy::DailyUsdRewards => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.daily_usd_rewards END {order_direction} NULLS LAST,
                CASE WHEN c.\"from\" > NOW() THEN c.\"from\" END ASC NULLS LAST,
                CASE WHEN c.\"to\" < NOW() THEN c.\"to\" END DESC NULLS LAST,
                c.id DESC"
            ),
        };

        let limit = page_size * (page_index + 1);

        let data_query = format!(
            "WITH group_key_of_campaign AS (
                SELECT group_key
                FROM campaign_targets
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3
            ),
            campaigns_group AS (
                SELECT c.*, t.body AS \"target\"
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    JOIN group_key_of_campaign gkoc ON t.group_key = gkoc.group_key
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.valid = TRUE
            ),
            paginated_campaigns AS (
                SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.\"from\",
                    c.\"to\",
                    c.created_at,
                    c.updated_at,
                    c.snapshotted_at,
                    c.\"target\",
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.apr END AS apr,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_usd_rewards END AS daily_usd_rewards,
                    s.body AS specification,
                    kpi.percentage AS kpi_measurement,
                    dawc.count AS distinct_accounts_with_claims
                FROM campaigns_group c
                    LEFT JOIN LATERAL (
                        SELECT ad.apr, ad.daily_usd_rewards
                        FROM api_data ad
                        WHERE ad.chain_type = c.chain_type
                            AND ad.chain_id = c.chain_id
                            AND ad.campaign_id = c.id
                        ORDER BY ad.inserted_at DESC
                        LIMIT 1
                    ) lad ON TRUE
                    LEFT JOIN specifications s ON s.chain_type = c.chain_type
                        AND s.chain_id = c.chain_id
                        AND s.campaign_id = c.id
                    LEFT JOIN (
                        SELECT
                            km.campaign_id,
                            AVG(LEAST(km.percentage, 1)) AS percentage
                        FROM kpi_measurements km
                            JOIN campaigns_group cg ON cg.id = km.campaign_id
                        WHERE km.chain_type = $1
                            AND km.chain_id = $2
                        GROUP BY km.campaign_id
                    ) kpi ON kpi.campaign_id = c.id
                    LEFT JOIN (
                        SELECT
                            c.campaign_id,
                            COUNT(DISTINCT c.account)::INT AS count
                        FROM claims c
                            JOIN campaigns_group cg ON cg.id = c.campaign_id
                        WHERE c.chain_type = $1
                            AND c.chain_id = $2
                            AND c.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                            AND c.account != '\\x0000000000000000000000000000000000000000000000000000000000000000'::BYTEA
                        GROUP BY c.campaign_id
                    ) dawc ON dawc.campaign_id = c.id
                WHERE {where_clause}
                ORDER BY {order_clause}
                LIMIT {limit}
            )
            SELECT
                c.id,
                c.\"from\",
                c.\"to\",
                c.created_at,
                c.updated_at,
                c.snapshotted_at,
                c.\"target\",
                d.asset AS distributable_asset,
                d.amount AS distributable_amount,
                d.remaining AS distributable_remaining,
                ldup.usd_price AS distributable_usd_price,
                c.apr,
                c.daily_usd_rewards,
                c.specification,
                c.kpi_measurement,
                c.distinct_accounts_with_claims
            FROM paginated_campaigns c
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN LATERAL (
                    SELECT usd_price
                    FROM distributable_usd_prices dup
                    WHERE dup.chain_type = d.chain_type
                        AND dup.chain_id = d.chain_id
                        AND dup.campaign_id = d.campaign_id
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
        .context("Could not fetch count/data for Metronome reward item campaigns")?;

        let total_items: i64 = count_rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        Ok(PaginatedData {
            total_items,
            campaigns: sorted_metronome_item_campaigns_from_rows(data_rows)?,
        })
    }
}
