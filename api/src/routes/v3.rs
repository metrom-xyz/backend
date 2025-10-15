pub mod campaigns;

use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::{types::chain_type::ChainType, warp::trace_route_success};
use utoipa::OpenApi;
use warp::{Filter, filters::BoxedFilter};

use crate::types::call_context::CallContext;

#[derive(OpenApi)]
#[openapi(paths(campaigns::get_campaigns, campaigns::get_campaign))]
pub struct ApiDoc;

pub fn get_routes(
    global_filter: BoxedFilter<(Arc<CallContext>,)>,
) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
    let v3_filter = global_filter.and(warp::get()).and(warp::path("v3"));

    let get_campaigns = v3_filter
        .clone()
        .and(warp::path!("campaigns"))
        .and(warp::query::<campaigns::GetCampaignsQuery>())
        .and_then(campaigns::get_campaigns)
        .with(trace_route_success("/v3/campaigns"));

    let get_campaign = v3_filter
        .clone()
        .and(warp::path!("campaigns" / ChainType / i32 / B256))
        .and_then(campaigns::get_campaign)
        .with(trace_route_success("/v3/campaigns/$chainType/$chainId/$id"));

    get_campaigns.or(get_campaign)
}
