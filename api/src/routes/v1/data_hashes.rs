use std::sync::Arc;

use alloy::primitives::B256;
use chrono::DateTime;
use metrom_commons::{api_error, unwrap_or_api_error, utoipa::UtoipaB256};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{reject::Rejection, Reply};

use crate::types::CallContext;

const MAX_TIME_RANGE_SECONDS: i32 = 60 * 60 * 24 * 7; // 1 week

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
    pub timestamp: i32,
    pub hash: UtoipaB256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub data_hashes: Vec<DataHash>,
}

/// Gets data hashes.
///
/// Given a chain and a campaign id, gets all the data hashes on Metrom in the
/// target chain, in the target time interval, for the target campaign.
#[utoipa::path(
    get,
    path = "/data-hashes/{chainId}/{campaignId}",
    tag = "Data hashes",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = UtoipaB256, Path, description = "The id of the targeted campaign."),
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
    chain_id: i32,
    campaign_id: B256,
    query: Query,
) -> Result<impl Reply, Rejection> {
    if query.to <= query.from {
        return Err(api_error!(
            "Invalid range: to ({}) comes before or is the same as from ({})",
            query.to,
            query.from
        ));
    }

    let range = query.to - query.from;
    if range > MAX_TIME_RANGE_SECONDS {
        return Err(api_error!(
            "The provided time range is {range} seconds, but {MAX_TIME_RANGE_SECONDS} is the maximum allowed"
        ));
    }

    let subgraph_client = call_context
        .chain_context
        .iter()
        .find(|(chain_context_chain_id, _)| **chain_context_chain_id == chain_id)
        .ok_or(api_error!(
            "No Metrom subgraph client for chain with id {chain_id}"
        ))?
        .1
        .metrom_subgraph_client
        .clone();

    let from = DateTime::from_timestamp(query.from as i64, 0)
        .ok_or(api_error!("Could not convert {} to timestamp", query.from))?
        .naive_utc();
    let to = DateTime::from_timestamp(query.to as i64, 0)
        .ok_or(api_error!("Could not convert {} to timestamp", query.to))?
        .naive_utc();

    let raw_data_hashes =
        unwrap_or_api_error!(
        subgraph_client.fetch_data_hashes_in_range(campaign_id, from, to).await,
        "Could not fetch data hashes from the subgraph in chain with id {chain_id} for campaign with id {campaign_id} between {from} to {to}"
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
            hash: raw_data_hash.data_hash.into(),
        })
    }

    Ok(warp::reply::json(&Response { data_hashes }))
}
