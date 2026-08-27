use std::sync::Arc;

use axum::{
    Json,
    extract::{Query as AxumQuery, State},
};
use chrono::Utc;
use metrom_commons::{
    constants::MAX_APR, http::ApiError, types::chain_type::ChainType, utils::decode_vector_query,
};
use reqwest_middleware::reqwest::StatusCode;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::{
    db::campaigns::{
        BaseCampaignsOrderBy, Campaign, CampaignFilters, CampaignStatus, Distributables,
        PaginatedData, PointCampaignsOrderBy,
    },
    routes::v2::campaigns::{CampaignsResponse, MAX_PAGE_SIZE, TvlRangeQuery, process_campaigns},
    types::call_context::CallContext,
};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetPointCampaignsQuery {
    /// The page to fetch (this is not 0 based).
    pub page: i32,
    /// The size of the page to fetch.
    pub page_size: i32,
    /// Optionally sorts the results by this parameter.
    pub order_by: Option<PointCampaignsOrderBy>,
    /// Whether the sorting must be performed in ascending order or not.
    pub asc: Option<bool>,
    /// Optionally filters the campaigns by the chain type where they live in.
    pub chain_types: Option<String>,
    /// Optionally filters the campaigns by the chain where they live in.
    pub chain_ids: Option<String>,
    /// Optionally filters the campaigns by their targeted protocol.
    pub protocols: Option<String>,
    /// Optionally filters the campaigns by their status.
    pub statuses: Option<String>,
    /// Optionally filters the campaigns by their underlying target's TVL.
    #[serde(flatten)]
    pub tvl_range: Option<TvlRangeQuery>,
}

/// Gets point campaigns.
///
/// Gets all the valid paginated point campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    operation_id = "get-point-campaigns-v2",
    path = "/campaigns/points",
    tag = "Campaigns",
    params(GetPointCampaignsQuery),
    responses(
        (status = 200, description = "A list of point campaigns respecting the given filtering rules.", body = CampaignsResponse)
    )
)]
pub async fn get_point_campaigns(
    State(call_context): State<Arc<CallContext>>,
    AxumQuery(query): AxumQuery<GetPointCampaignsQuery>,
) -> Result<Json<CampaignsResponse>, ApiError> {
    if query.page <= 0 {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "Negative page size given".into(),
            cause: None,
        });
    }
    let page_index = query.page - 1;

    if query.page_size > MAX_PAGE_SIZE {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid page size {} given: can't be more than {}",
                query.page_size, MAX_PAGE_SIZE
            ),
            cause: None,
        });
    };

    let order_by = query
        .order_by
        .unwrap_or(PointCampaignsOrderBy::DailyPointsPer1k);

    macro_rules! parse_vector_query {
        ($ty:ty, $query:expr, $error_log:expr) => {
            if let Some(query) = $query {
                Some(
                    decode_vector_query::<$ty>(query)
                        .map_err(|cause| ApiError {
                            status: StatusCode::BAD_REQUEST,
                            message: $error_log.into(),
                            cause: Some(cause.into()),
                        })?
                        .into_iter()
                        .collect(),
                )
            } else {
                None
            }
        };
    }

    let chain_types: Option<Vec<ChainType>> =
        parse_vector_query!(ChainType, query.chain_types, "Invalid chain types filter");
    let chain_ids: Option<Vec<i32>> =
        parse_vector_query!(i32, query.chain_ids, "Invalid chain ids filter");
    let protocols: Option<Vec<String>> =
        parse_vector_query!(String, query.protocols, "Invalid protocols filter");
    let statuses: Option<Vec<CampaignStatus>> =
        parse_vector_query!(CampaignStatus, query.statuses, "Invalid statuses filter");

    let tvl_range = if let Some(range) = query.tvl_range {
        if range.tvl_from < 0.0 || range.tvl_from >= range.tvl_to || range.tvl_to > MAX_APR {
            return Err(ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "Invalid TVL range {} to {} provided",
                    range.tvl_from, range.tvl_to
                ),
                cause: None,
            });
        }
        Some((range.tvl_from, range.tvl_to))
    } else {
        None
    };

    let configured_chain_ids: Vec<i32> = call_context
        .chain_context
        .iter()
        .filter(|(chain_type, _)| {
            chain_types
                .as_ref()
                .is_none_or(|chain_types| chain_types.contains(chain_type))
        })
        .flat_map(|(_, chains)| chains.keys().copied())
        .collect();
    let chain_ids = match chain_ids.clone() {
        Some(requested) => Some(
            requested
                .into_iter()
                .filter(|chain_id| configured_chain_ids.contains(chain_id))
                .collect(),
        ),
        None => Some(configured_chain_ids),
    };

    let campaigns = call_context
        .db
        .get_point_campaigns(
            page_index,
            query.page_size,
            order_by,
            query.asc.unwrap_or_default(),
            CampaignFilters {
                ids: None,
                chain_types: chain_types.clone(),
                chain_ids,
                protocols: protocols.clone(),
                statuses: statuses.clone(),
                tvl_range,
            },
        )
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not read point campaigns from the database".into(),
            cause: Some(cause),
        })?;

    let paginated_campaigns = merge_point_campaigns(
        campaigns,
        page_index,
        query.page_size,
        order_by,
        query.asc.unwrap_or_default(),
    );

    let processed_campaigns = process_campaigns(call_context, paginated_campaigns.campaigns)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not process point campaigns".into(),
            cause: Some(cause),
        })?;

    Ok(Json(CampaignsResponse {
        campaigns: processed_campaigns,
        total_items: paginated_campaigns.total_items,
    }))
}

fn merge_point_campaigns(
    paginated_campaigns: Vec<PaginatedData<Campaign>>,
    page_index: i32,
    page_size: i32,
    order_by: PointCampaignsOrderBy,
    order_direction_asc: bool,
) -> PaginatedData<Campaign> {
    let now = Utc::now().naive_utc();

    let mut active = vec![];
    let mut upcoming = vec![];
    let mut ended = vec![];
    let mut total_items = 0;
    for page in paginated_campaigns {
        for campaign in page.campaigns {
            if campaign.from <= now && campaign.to >= now {
                active.push(campaign);
            } else if campaign.from > now {
                upcoming.push(campaign);
            } else {
                ended.push(campaign)
            }
        }
        total_items += page.total_items;
    }

    active.sort_by(|x, y| {
        use std::cmp::Ordering::*;

        let ordering = match order_by {
            PointCampaignsOrderBy::Base(order_by) => match order_by {
                BaseCampaignsOrderBy::From => x.from.cmp(&y.from),
                BaseCampaignsOrderBy::UsdTvl => x.usd_tvl.partial_cmp(&y.usd_tvl).unwrap_or(Equal),
            },
            PointCampaignsOrderBy::DailyPointsPer1k => {
                let x_daily_points_per_1k = match x.distributables {
                    Some(Distributables::Rewards(_)) | None => None,
                    Some(Distributables::FixedPoints(ref points)) => points.daily_per_1k,
                    Some(Distributables::DynamicPoints(ref points)) => points.daily_per_1k,
                };

                let y_daily_points_per_1k = match y.distributables {
                    Some(Distributables::Rewards(_)) | None => None,
                    Some(Distributables::FixedPoints(ref points)) => points.daily_per_1k,
                    Some(Distributables::DynamicPoints(ref points)) => points.daily_per_1k,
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

    upcoming.sort_by_key(|c| c.from);
    ended.sort_by_key(|y| std::cmp::Reverse(y.to));

    let mut campaigns = Vec::with_capacity(active.len() + upcoming.len() + ended.len());
    campaigns.extend(active);
    campaigns.extend(upcoming);
    campaigns.extend(ended);

    PaginatedData {
        total_items,
        campaigns: campaigns
            .into_iter()
            .skip((page_index * page_size) as usize)
            .take(page_size as usize)
            .collect(),
    }
}
