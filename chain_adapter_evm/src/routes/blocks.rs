use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
};
use chrono::DateTime;
use metrom_commons::{http::ApiError, types::BlockNumberAndTimestamp};
use reqwest::StatusCode;

use crate::types::context::CallContext;

pub async fn fetch_latest_safe(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
) -> Result<Json<BlockNumberAndTimestamp>, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let block = chain_context
        .resolvers
        .blocks
        .resolve_latest_safe()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not resolve latest safe block for chain with id {chain_id}"),
            cause: Some(cause.into()),
        })?;

    Ok(Json(block))
}

pub async fn fetch_at_timestamp(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_id, timestamp)): Path<(i32, i64)>,
) -> Result<Json<BlockNumberAndTimestamp>, ApiError> {
    let timestamp = DateTime::from_timestamp(timestamp, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Invalid timestamp {timestamp}"),
            cause: None,
        })?
        .naive_utc();

    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let block = chain_context
        .resolvers
        .blocks
        .resolve_at_timestamp(timestamp)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve block at timestamp {timestamp} for chain with id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(block))
}
