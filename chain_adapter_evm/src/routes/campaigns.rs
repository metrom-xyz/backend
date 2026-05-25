use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use metrom_chain_adapter_commons::DistributeRewardsBundle;
use metrom_commons::http::ApiError;

use crate::types::context::CallContext;

pub async fn distribute_rewards(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Json(body): Json<Vec<DistributeRewardsBundle>>,
) -> Result<StatusCode, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let tx_manager = chain_context
        .tx_manager
        .as_ref()
        .ok_or_else(|| ApiError {
            status: StatusCode::FORBIDDEN,
            message: format!("Chain with id {chain_id} is configured as read-only"),
            cause: None,
        })?;

    tx_manager
        .update_campaigns(body)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not broadcast the campaigns update transaction on-chain".into(),
            cause: Some(cause),
        })?;

    Ok(StatusCode::OK)
}
