use std::sync::Arc;

use chrono::DateTime;
use metrom_commons::unwrap_or_api_error;
use reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::context::CallContext;

pub async fn fetch_latest_safe(
    call_context: Arc<CallContext>,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.chain_context.get(&chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with id {chain_id}"
    );

    let block = unwrap_or_api_error!(
        chain_context.resolvers.blocks.resolve_latest_safe().await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve latest safe block for chain with id {chain_id}"
    );

    Ok(warp::reply::json(&block))
}

pub async fn fetch_at_timestamp(
    call_context: Arc<CallContext>,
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
        call_context.chain_context.get(&chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with id {chain_id}"
    );

    let block = unwrap_or_api_error!(
        chain_context
            .resolvers
            .blocks
            .resolve_at_timestamp(timestamp)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve block at timestamp {timestamp} for chain with id {chain_id}"
    );

    Ok(warp::reply::json(&block))
}
