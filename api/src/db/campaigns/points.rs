use std::fmt::Write;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio::try_join;
use tokio_postgres::types::{ToSql, Type};
use utoipa::ToSchema;

use crate::db::{
    Db,
    campaigns::{
        BaseCampaignsOrderBy, Campaign, CampaignFilters, CampaignStatus, Distributables,
        PaginatedCampaigns, sorted_metronome_campaigns_from_rows,
        sorted_points_distributor_campaigns_from_rows,
    },
};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PointCampaignsOrderBy {
    Base(BaseCampaignsOrderBy),
    DailyPointsPer1k,
}

impl Db {
    pub async fn get_point_campaigns(
        &self,
        page_index: i32,
        page_size: i32,
        order_by: PointCampaignsOrderBy,
        order_direction_asc: bool,
        filters: CampaignFilters,
    ) -> anyhow::Result<PaginatedCampaigns> {
        let metronome_campaigns = self
            .get_metronome_points_campaigns(
                page_index,
                page_size,
                order_by,
                order_direction_asc,
                filters.clone(),
            )
            .await
            .context("Could not fetch metronome points campaigns")?;

        let points_distributor_campaigns = self
            .get_points_distributor_campaigns(
                page_index,
                page_size,
                order_by,
                order_direction_asc,
                filters,
            )
            .await
            .context("Could not fetch point distributor campaigns")?;

        Ok(merge_point_campaigns(
            metronome_campaigns,
            points_distributor_campaigns,
            page_index,
            page_size,
            order_by,
            order_direction_asc,
        ))
    }

    async fn get_metronome_points_campaigns(
        &self,
        page_index: i32,
        page_size: i32,
        order_by: PointCampaignsOrderBy,
        order_direction_asc: bool,
        filters: CampaignFilters,
    ) -> anyhow::Result<PaginatedCampaigns> {
        let mut where_clause: String = "c.valid = TRUE AND c.points IS TRUE".into();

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
                    CampaignStatus::Active => {
                        or_chain.push("c.\"from\" <= NOW() AND c.\"to\" >= NOW()")
                    }
                    CampaignStatus::Upcoming => or_chain.push("c.\"from\" > NOW()"),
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
                    SELECT apr, usd_tvl, daily_points_per_1k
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
            PointCampaignsOrderBy::Base(BaseCampaignsOrderBy::From) => format!("c.\"from\" {order_direction}"),
            PointCampaignsOrderBy::Base(BaseCampaignsOrderBy::UsdTvl) => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.usd_tvl END {order_direction} NULLS LAST,
                CASE WHEN c.\"from\" > NOW() THEN c.\"from\" END ASC NULLS LAST,
                CASE WHEN c.\"to\" < NOW() THEN c.\"to\" END DESC NULLS LAST,
                c.id DESC"
            ),
            PointCampaignsOrderBy::DailyPointsPer1k => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.daily_points_per_1k END {order_direction} NULLS LAST,
                CASE WHEN c.\"from\" > NOW() THEN c.\"from\" END ASC NULLS LAST,
                CASE WHEN c.\"to\" < NOW() THEN c.\"to\" END DESC NULLS LAST,
                c.id DESC"
            ),
        };

        let limit = (page_index + 1) * page_size;
        data_params.push((&limit, Type::INT4));

        let data_query = format!(
            "SELECT
                c.chain_type,
                c.chain_id,
                c.id,
                c.\"from\",
                c.\"to\",
                c.created_at,
                c.updated_at,
                c.snapshotted_at,
                t.body AS target,
                NULL::BYTEA AS distributable_asset,
                d.amount AS distributable_amount,
                CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_points_per_1k END AS daily_points_per_1k,
                NULL::DOUBLE PRECISION AS apr,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns c
                JOIN campaign_targets t ON c.chain_type = t.chain_type
                    AND c.chain_id = t.chain_id
                    AND c.id = t.campaign_id
                JOIN distributables d ON c.chain_type = d.chain_type
                    AND c.chain_id = d.chain_id
                    AND c.id = d.campaign_id
                LEFT JOIN LATERAL (
                    SELECT apr, usd_tvl, daily_points_per_1k
                    FROM api_data
                    WHERE chain_type = c.chain_type
                        AND chain_id = c.chain_id
                        AND campaign_id = c.id
                    ORDER BY inserted_at DESC
                    LIMIT 1
                ) lad ON TRUE
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            WHERE {where_clause}
            ORDER BY {order_clause}
            LIMIT ${}",
            data_params.len(),
        );

        let connection = self.metronome.get().await?;

        let (count_rows, data_rows) = try_join!(
            connection.query_typed(&count_query, &count_params),
            connection.query_typed(&data_query, &data_params)
        )
        .context("Could not fetch count/data for Metronome point campaigns")?;

        let total_items: i64 = count_rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        Ok(PaginatedCampaigns {
            total_items,
            campaigns: sorted_metronome_campaigns_from_rows(data_rows)?,
        })
    }

    async fn get_points_distributor_campaigns(
        &self,
        page_index: i32,
        page_size: i32,
        order_by: PointCampaignsOrderBy,
        order_direction_asc: bool,
        filters: CampaignFilters,
    ) -> anyhow::Result<PaginatedCampaigns> {
        let mut where_clause: String = "TRUE".into();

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

        if let Some(ref protocols) = filters.protocols {
            write!(
                where_clause,
                " AND COALESCE(alt.dex, gv1lt.brand, c.brand) = ANY(${})",
                count_params.len() + 1
            )
            .unwrap();
            count_params.push((protocols, Type::VARCHAR_ARRAY));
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
                LEFT JOIN LATERAL (
                    SELECT usd_tvl
                    FROM api_datas
                    WHERE chain_type = c.chain_type
                        AND chain_id = c.chain_id
                        AND campaign_id = c.id
                    ORDER BY inserted_at DESC
                    LIMIT 1
                ) lad ON TRUE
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
            WHERE {where_clause}"
        );

        let mut data_params = count_params.clone();

        let order_direction = if order_direction_asc { "ASC" } else { "DESC" };
        let order_clause = match order_by {
            PointCampaignsOrderBy::Base(BaseCampaignsOrderBy::From) => {
                format!("c.\"from\" {order_direction}")
            }
            PointCampaignsOrderBy::Base(BaseCampaignsOrderBy::UsdTvl) => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.usd_tvl END {order_direction} NULLS LAST,
                CASE WHEN c.\"from\" > NOW() THEN c.\"from\" END ASC NULLS LAST,
                CASE WHEN c.\"to\" < NOW() THEN c.\"to\" END DESC NULLS LAST,
                c.id DESC"
            ),
            PointCampaignsOrderBy::DailyPointsPer1k => format!(
                "CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                    WHEN c.\"from\" > NOW() THEN 2
                    ELSE 3
                END ASC,
                CASE
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW()
                    THEN (86400.0 / c.interval_seconds * c.multiplier * 1000.0)
                END {order_direction} NULLS LAST,
                CASE WHEN c.\"from\" > NOW() THEN c.\"from\" END ASC NULLS LAST,
                CASE WHEN c.\"to\" < NOW() THEN c.\"to\" END DESC NULLS LAST,
                c.id DESC"
            ),
        };

        let limit = (page_index + 1) * page_size;
        data_params.push((&limit, Type::INT4));

        let data_query = format!(
            "SELECT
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
                    WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW()
                    THEN (86400.0 / c.interval_seconds * c.multiplier * 1000.0)
                END AS usd_tvl,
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
            FROM campaigns c
                LEFT JOIN LATERAL (
                    SELECT usd_tvl
                    FROM api_datas
                    WHERE chain_type = c.chain_type
                        AND chain_id = c.chain_id
                        AND campaign_id = c.id
                    ORDER BY inserted_at DESC
                    LIMIT 1
                ) lad ON TRUE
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
            LIMIT ${}",
            data_params.len(),
        );

        let connection = self.metronome.get().await?;

        let (count_rows, data_rows) = try_join!(
            connection.query_typed(&count_query, &count_params),
            connection.query_typed(&data_query, &data_params)
        )
        .context("Could not fetch count/data for points distributor campaigns")?;

        let total_items: i64 = count_rows
            .first()
            .map_or(0, |r| r.try_get("total_items").unwrap_or(0));

        Ok(PaginatedCampaigns {
            total_items,
            campaigns: sorted_points_distributor_campaigns_from_rows(data_rows)?,
        })
    }
}

fn merge_point_campaigns(
    a: PaginatedCampaigns,
    b: PaginatedCampaigns,
    page_index: i32,
    page_size: i32,
    order_by: PointCampaignsOrderBy,
    order_direction_asc: bool,
) -> PaginatedCampaigns {
    let mut campaigns: Vec<Campaign> = a.campaigns.into_iter().chain(b.campaigns).collect();

    campaigns.sort_by(|x, y| {
        use std::cmp::Ordering::*;

        let ordering = match order_by {
            PointCampaignsOrderBy::Base(order_by) => match order_by {
                BaseCampaignsOrderBy::From => x.from.cmp(&y.from),
                BaseCampaignsOrderBy::UsdTvl => x.usd_tvl.partial_cmp(&y.usd_tvl).unwrap_or(Equal),
            },
            PointCampaignsOrderBy::DailyPointsPer1k => {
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
        };

        if order_direction_asc {
            ordering
        } else {
            ordering.reverse()
        }
    });

    let total_items = (a.total_items + b.total_items) as i64;
    let campaigns = campaigns
        .into_iter()
        .skip((page_index * page_size) as usize)
        .take(page_size as usize)
        .collect();

    PaginatedCampaigns {
        total_items,
        campaigns,
    }
}
