use std::sync::Arc;

use alloy::primitives::B256;
use chrono::DateTime;
use metrom_commons::{api_error, types::chain_type::ChainType, unwrap_or_api_error};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{constants::KPI_MEASUREMENTS_MAX_TIME_RANGE_SECONDS, types::call_context::CallContext};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Query {
    /// From when to fetch the KPI measurements (UNIX epoch timestamp).
    pub from: i32,
    /// Until when to fetch the KPI measurements (UNIX epoch timestamp).
    pub to: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KpiMeasurement {
    pub from: i32,
    pub to: i32,
    pub percentage: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub measurements: Vec<KpiMeasurement>,
}

/// Gets KPI measurements.
///
/// Given a chain id and an id for a campaign with a KPI attached, returns a list of the KPI
/// measurements that have been performed up until now, if any. The measurements are always aggregated
/// in 30-minute batches.
#[utoipa::path(
    get,
    operation_id = "get-kpi-measurements-v2",
    path = "/kpi-measurements/{chainType}/{chainId}/{campaignId}",
    tag = "KPI measurements",
    params(
        ("chainType" = i32, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = String, Path, description = "The id of the targeted campaign."),
        Query
    ),
    responses(
        (
            status = 200,
            description = "A full list of KPI measurements that have been performed in the provided time interval.",
            body = Response
        )
    ),
)]
pub async fn get_kpi_measurements(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    query: Query,
) -> Result<impl Reply, Rejection> {
    if query.to <= query.from {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid time range: to ({}) comes before or is the same as from ({})",
            query.to,
            query.from
        );
    }

    let range = query.to - query.from;
    if range > KPI_MEASUREMENTS_MAX_TIME_RANGE_SECONDS {
        api_error!(
            StatusCode::BAD_REQUEST,
            "The provided time range is too long: {range} while the maximum is {KPI_MEASUREMENTS_MAX_TIME_RANGE_SECONDS}"
        );
    }

    let from = unwrap_or_api_error!(
        DateTime::from_timestamp(query.from as i64, 0),
        StatusCode::BAD_REQUEST,
        "Could not convert from timestamp {}",
        query.from
    )
    .naive_utc();
    let to = unwrap_or_api_error!(
        DateTime::from_timestamp(query.to as i64, 0),
        StatusCode::BAD_REQUEST,
        "Could not convert to timestamp {}",
        query.to
    )
    .naive_utc();

    let mut measurements = vec![];
    for measurement in unwrap_or_api_error!(
        call_context
            .db
            .get_kpi_measurements(chain_type, chain_id, campaign_id, from, to)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not get KPI measurements from the database for campaign with id {campaign_id} in chain with type {chain_type} and id {chain_id} from {from} to {to}"
    ).into_iter()
    {
        measurements.push(KpiMeasurement {
            from: measurement.from.and_utc().timestamp() as i32,
            to: measurement.to.and_utc().timestamp() as i32,
            percentage: measurement.percentage,
        })
    }

    Ok(warp::reply::json(&Response { measurements }))
}
