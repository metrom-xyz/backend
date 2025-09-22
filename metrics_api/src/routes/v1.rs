mod base;

use std::sync::Arc;

use metrom_commons::warp::trace_route_success;
use utoipa::OpenApi;
use warp::{Filter, filters::BoxedFilter};

use crate::types::CallContext;

#[derive(OpenApi)]
#[openapi(paths(base::get_base))]
pub struct ApiDoc;

pub fn get_routes(
    global_filter: BoxedFilter<(Arc<CallContext>,)>,
) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
    let v1_filter = global_filter.and(warp::get()).and(warp::path("v1"));

    v1_filter
        .clone()
        .and(warp::path!("base"))
        .and_then(base::get_base)
        .with(trace_route_success("/v1/base"))
}
