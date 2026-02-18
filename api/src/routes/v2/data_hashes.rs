use std::sync::Arc;

use alloy::primitives::B256;
use chrono::DateTime;
use metrom_commons::{api_error, types::chain_type::ChainType, unwrap_or_api_error};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Reply, reject::Rejection};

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
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    query: Query,
) -> Result<impl Reply, Rejection> {
    if query.to <= query.from {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid range: to ({}) comes before or is the same as from ({})",
            query.to,
            query.from
        );
    }

    let range = query.to - query.from;
    if range > DATA_HASHES_MAX_TIME_RANGE_SECONDS {
        api_error!(
            StatusCode::BAD_REQUEST,
            "The provided time range is {range} seconds, but {DATA_HASHES_MAX_TIME_RANGE_SECONDS} is the maximum allowed"
        );
    }

    let chain_context = unwrap_or_api_error!(
        call_context.chain_context_by_type_and_id(chain_type, chain_id),
        StatusCode::INTERNAL_SERVER_ERROR,
        "No Metrom data source for chain with type {chain_type} and id {chain_id}"
    );

    let from = unwrap_or_api_error!(
        DateTime::from_timestamp(query.from as i64, 0),
        StatusCode::BAD_REQUEST,
        "Could not convert {} to timestamp",
        query.from
    )
    .naive_utc();
    let to = unwrap_or_api_error!(
        DateTime::from_timestamp(query.to as i64, 0),
        StatusCode::BAD_REQUEST,
        "Could not convert {} to timestamp",
        query.to
    )
    .naive_utc();

    let metrom_data_source = unwrap_or_api_error!(
        chain_context
            .data_sources
            .try_get_metrom(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "No Metrom data source"
    );

    let raw_data_hashes = unwrap_or_api_error!(
        metrom_data_source
            .fetch_data_hashes_in_range(campaign_id, from, to)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not fetch data hashes from the data source in chain with type {chain_type} and id {chain_id} for campaign with id {campaign_id} between {from} to {to}"
    );

    if raw_data_hashes.is_empty() {
        return Ok(warp::reply::json(&Response {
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

    Ok(warp::reply::json(&Response { data_hashes }))
}
