use std::sync::Arc;

use alloy::primitives::B256;
use chrono::DateTime;
use metrom_commons::{api_error, unwrap_or_api_error};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::types::CallContext;

const MAX_TIME_RANGE_SECONDS: i32 = 60 * 60 * 24 * 7; // 1 week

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
    path = "/kpi-measurements/{chainId}/{campaignId}",
    tag = "KPI measurements",
    params(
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
    chain_id: i32,
    campaign_id: B256,
    query: Query,
) -> Result<impl Reply, Rejection> {
    if query.to <= query.from {
        return Err(api_error!(
            "Invalid time range: to ({}) comes before or is the same as from ({})",
            query.to,
            query.from
        ));
    }

    let range = query.to - query.from;
    if range > MAX_TIME_RANGE_SECONDS {
        return Err(api_error!(
            "The provided time range is too long: {range} while the maximum is {MAX_TIME_RANGE_SECONDS}"
        ));
    }

    let from = unwrap_or_api_error!(
        DateTime::from_timestamp(query.from as i64, 0),
        "Could not convert from timestamp {}",
        query.from
    )
    .naive_utc();
    let to = unwrap_or_api_error!(
        DateTime::from_timestamp(query.to as i64, 0),
        "Could not convert to timestamp {}",
        query.to
    )
    .naive_utc();

    let mut measurements = vec![];
    for measurement in unwrap_or_api_error!(
        call_context
            .db
            .get_kpi_measurements(chain_id, campaign_id, from, to)
            .await,
        "Could not get KPI measurements from the database for campaign with id {campaign_id} in chain with id {chain_id} from {from} to {to}"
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
