use std::sync::Arc;

use alloy::primitives::B256;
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

use crate::{constants::DATA_HASHES_MAX_TIME_RANGE_SECONDS, types::call_context::CallContext};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Query {
    /// From when to fetch the activities (UNIX epoch timestamp).
    pub from: i32,
    /// Until when to fetch the activities (UNIX epoch timestamp).
    pub to: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DataHash {
    /// The timestamp
    pub timestamp: i32,
    #[schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001")]
    /// The data hash
    pub hash: B256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// The data hashes
    pub data_hashes: Vec<DataHash>,
}

/// Gets data hashes.
///
/// Given a chain and a campaign id, gets all the data hashes on Metrom in the
/// target chain, in the target time interval, for the target campaign.
#[utoipa::path(
    get,
    operation_id = "get-data-hashes-v2",
    path = "/data-hashes/{chainType}/{chainId}/{campaignId}",
    tag = "Data hashes",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = String, Path, description = "The id of the targeted campaign.", example = "0x0000000000000000000000000000000000000000000000000000000000000001"),
        Query
    ),
    responses(
        (
            status = 200,
            description = "A full list of data hashes for the targeted campaign on Metrom in the searched time interval.",
            body = Response
        )
    ),
)]
pub async fn get_data_hashes(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, campaign_id)): Path<(ChainType, i32, String)>,
    AxumQuery(query): AxumQuery<Query>,
) -> Result<Json<Response>, ApiError> {
    if query.to <= query.from {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid range: to ({}) comes before or is the same as from ({})",
                query.to, query.from
            ),
            cause: None,
        });
    }

    let range = query.to - query.from;
    if range > DATA_HASHES_MAX_TIME_RANGE_SECONDS {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "The provided time range is {range} seconds, but {DATA_HASHES_MAX_TIME_RANGE_SECONDS} is the maximum allowed"
            ),
            cause: None,
        });
    }

    call_context
        .chain_context_by_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Unsupported chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause),
        })?;

    let from = DateTime::from_timestamp(query.from as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert {} to timestamp", query.from),
            cause: None,
        })?
        .naive_utc();
    let to = DateTime::from_timestamp(query.to as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert {} to timestamp", query.to),
            cause: None,
        })?
        .naive_utc();

    let campaign_id = ChainScopedB256::decode(chain_type, &campaign_id).map_err(|cause| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: format!("Invalid campaign id {campaign_id} for chain type {chain_type}"),
        cause: Some(cause.into()),
    })?;

    let raw_data_hashes = call_context
        .resolver
        .resolve_data_hashes_in_chain(chain_type, chain_id, campaign_id, from, to)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve data hashes in chain with type {chain_type} and id {chain_id} for campaign with id {campaign_id} between {from} to {to}"
            ),
            cause: Some(cause.into()),
        })?;

    if raw_data_hashes.is_empty() {
        return Ok(Json(Response {
            data_hashes: vec![],
        }));
    }

    let mut data_hashes = vec![];
    for raw_data_hash in raw_data_hashes.into_iter() {
        data_hashes.push(DataHash {
            timestamp: raw_data_hash.timestamp.and_utc().timestamp() as i32,
            hash: raw_data_hash.data_hash,
        })
    }

    Ok(Json(Response { data_hashes }))
}
