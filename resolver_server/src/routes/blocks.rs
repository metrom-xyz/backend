use std::sync::Arc;

use chrono::DateTime;
use metrom_commons::{types::chain_type::ChainType, unwrap_or_api_error};
use reqwest_middleware::reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve_latest_safe(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.by_chain_type_and_id(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with type {chain_type} and id {chain_id}"
    );

    let block = unwrap_or_api_error!(
        chain_context
            .chain_adapter_client
            .fetch_latest_safe_block()
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve latest safe block for chain with id {chain_id}"
    );

    Ok(warp::reply::json(&block))
}

pub async fn resolve_at(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    timestamp: i64,
) -> Result<impl Reply, Rejection> {
    let timestamp = unwrap_or_api_error!(
        DateTime::from_timestamp(timestamp, 0),
        StatusCode::BAD_REQUEST,
        "Invalid timestamp {timestamp}"
    )
    .naive_utc();

    let chain_context = unwrap_or_api_error!(
        call_context.by_chain_type_and_id(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with type {chain_type} and id {chain_id}"
    );

    let block = unwrap_or_api_error!(
        chain_context
            .chain_adapter_client
            .fetch_block_at(timestamp)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve block at timestamp {timestamp} for chain with id {chain_id}"
    );

    Ok(warp::reply::json(&block))
}
