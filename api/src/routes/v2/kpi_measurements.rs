use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use chrono::DateTime;
use metrom_commons::{
    http::ApiError,
    types::{chain_scoped_b256::ChainScopedB256, chain_type::ChainType},
};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, campaign_id)): Path<(ChainType, i32, String)>,
    AxumQuery(query): AxumQuery<Query>,
) -> Result<Json<Response>, ApiError> {
    if query.to <= query.from {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid time range: to ({}) comes before or is the same as from ({})",
                query.to, query.from
            ),
            cause: None,
        });
    }

    let range = query.to - query.from;
    if range > KPI_MEASUREMENTS_MAX_TIME_RANGE_SECONDS {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "The provided time range is too long: {range} while the maximum is {KPI_MEASUREMENTS_MAX_TIME_RANGE_SECONDS}"
            ),
            cause: None,
        });
    }

    let from = DateTime::from_timestamp(query.from as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert from timestamp {}", query.from),
            cause: None,
        })?
        .naive_utc();
    let to = DateTime::from_timestamp(query.to as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert to timestamp {}", query.to),
            cause: None,
        })?
        .naive_utc();

    let campaign_id = ChainScopedB256::decode(chain_type, &campaign_id).map_err(|cause| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: format!("Invalid campaign id {campaign_id} for chain type {chain_type}"),
        cause: Some(cause.into()),
    })?;

    let raw_measurements = call_context
        .db
        .get_kpi_measurements(chain_type, chain_id, campaign_id, from, to)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not get KPI measurements from the database for campaign with id {campaign_id} in chain with type {chain_type} and id {chain_id} from {from} to {to}"
            ),
            cause: Some(cause),
        })?;

    let mut measurements = vec![];
    for measurement in raw_measurements.into_iter() {
        measurements.push(KpiMeasurement {
            from: measurement.from.and_utc().timestamp() as i32,
            to: measurement.to.and_utc().timestamp() as i32,
            percentage: measurement.percentage,
        })
    }

    Ok(Json(Response { measurements }))
}
