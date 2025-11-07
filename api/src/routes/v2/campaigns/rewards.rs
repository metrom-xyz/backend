use std::sync::Arc;

use metrom_commons::{
    api_error, types::chain_type::ChainType, unwrap_or_api_error, utils::decode_vector_query,
};
use reqwest::StatusCode;
use serde::Deserialize;
use utoipa::IntoParams;
use warp::{reject::Rejection, reply::Reply};

use crate::{
    constants::MAX_APR,
    db::campaigns::{CampaignFilters, CampaignStatus, PaginatedCampaigns, RewardCampaignsOrderBy},
    routes::v2::campaigns::{CampaignsResponse, MAX_PAGE_SIZE, TvlRangeQuery, process_campaigns},
    types::call_context::CallContext,
};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetRewardCampaignsQuery {
    /// The page to fetch (this is not 0 based).
    pub page: i32,
    /// The size of the page to fetch.
    pub page_size: i32,
    /// Optionally sorts the results by this parameter.
    pub order_by: Option<RewardCampaignsOrderBy>,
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

/// Gets reward campaigns.
///
/// Gets all the valid paginated reward campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    operation_id = "get-reward-campaigns-v2",
    path = "/campaigns/rewards",
    tag = "Campaigns",
    params(GetRewardCampaignsQuery),
    responses(
        (status = 200, description = "A list of reward campaigns respecting the given filtering rules.", body = CampaignsResponse)
    )
)]
pub async fn get_reward_campaigns(
    call_context: Arc<CallContext>,
    query: GetRewardCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    if query.page <= 0 {
        api_error!(StatusCode::BAD_REQUEST, "Negative page size given");
    }

    if query.page_size > MAX_PAGE_SIZE {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid page size {} given: can't be more than {}",
            query.page_size,
            MAX_PAGE_SIZE
        );
    };

    macro_rules! parse_vector_query {
        ($query:expr, $error_log:expr) => {
            if let Some(query) = $query {
                Some(
                    unwrap_or_api_error!(
                        decode_vector_query(query),
                        StatusCode::BAD_REQUEST,
                        $error_log
                    )
                    .into_iter()
                    .collect(),
                )
            } else {
                None
            }
        };
    }

    let chain_types: Option<Vec<ChainType>> =
        parse_vector_query!(query.chain_types, "Invalid chain types filter");
    let chain_ids: Option<Vec<i32>> =
        parse_vector_query!(query.chain_ids, "Invalid chain ids filter");
    let protocols: Option<Vec<String>> =
        parse_vector_query!(query.protocols, "Invalid protocols filter");
    let statuses: Option<Vec<CampaignStatus>> =
        parse_vector_query!(query.statuses, "Invalid statuses filter");

    let tvl_range = if let Some(range) = query.tvl_range {
        if range.tvl_from < 0.0 || range.tvl_from >= range.tvl_to || range.tvl_to > MAX_APR {
            api_error!(
                StatusCode::BAD_REQUEST,
                "Invalid TVL range {} to {} provided",
                range.tvl_from,
                range.tvl_to
            );
        }
        Some((range.tvl_from, range.tvl_to))
    } else {
        None
    };

    let PaginatedCampaigns {
        campaigns: raw_campaigns,
        total_items,
    } = unwrap_or_api_error!(
        call_context
            .db
            .get_reward_campaigns(
                query.page - 1,
                query.page_size,
                query.order_by.unwrap_or(RewardCampaignsOrderBy::Apr),
                query.asc.unwrap_or_default(),
                CampaignFilters {
                    chain_types,
                    chain_ids,
                    protocols,
                    statuses,
                    tvl_range,
                },
            )
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read reward campaigns from the database"
    );

    let processed_campaigns = unwrap_or_api_error!(
        process_campaigns(call_context, raw_campaigns).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not process reward campaigns"
    );

    Ok(warp::reply::json(&CampaignsResponse {
        campaigns: processed_campaigns,
        total_items,
    }))
}
