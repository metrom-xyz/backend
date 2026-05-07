use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    response::IntoResponse,
};
use chrono::DateTime;
use metrom_commons::{http::ApiError, types::chain_type::ChainType};
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve_latest_safe(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id)): Path<(ChainType, i32)>,
) -> Result<impl IntoResponse, ApiError> {
    let chain_context = call_context
        .by_chain_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    let block = chain_context
        .chain_adapter_client
        .fetch_latest_safe_block()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve latest safe block for chain with id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(block))
}

pub async fn resolve_at(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, timestamp)): Path<(ChainType, i32, i64)>,
) -> Result<impl IntoResponse, ApiError> {
    let timestamp = DateTime::from_timestamp(timestamp, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Invalid timestamp {timestamp}"),
            cause: None,
        })?
        .naive_utc();

    let chain_context = call_context
        .by_chain_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    let block = chain_context
        .chain_adapter_client
        .fetch_block_at(timestamp)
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
