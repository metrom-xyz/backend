use std::sync::Arc;

use alloy::primitives::B256;
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use chrono::NaiveDateTime;
use metrom_commons::{http::ApiError, types::address::Address};
use serde::Deserialize;

use crate::db::Db;

pub struct ApiState {
    pub db: Db,
}

#[derive(Deserialize)]
pub struct RegisterPayload {
    pub chain_id: i32,
    pub pool: Address,
    pub campaign_id: B256,
    pub from_time: NaiveDateTime,
    pub to_time: NaiveDateTime,
}

pub fn router(state: Arc<ApiState>) -> Router {
    Router::new()
        .route("/v1/register", post(register))
        .route("/v1/health", get(health))
        .with_state(state)
}

async fn health() -> StatusCode {
    StatusCode::OK
}

async fn register(
    State(state): State<Arc<ApiState>>,
    Json(payload): Json<RegisterPayload>,
) -> Result<StatusCode, ApiError> {
    if payload.from_time >= payload.to_time {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "from_time {} must be earlier than to_time {}",
                payload.from_time, payload.to_time
            ),
            cause: None,
        });
    }

    tracing::info!(
        chain_id = payload.chain_id,
        pool = %payload.pool,
        campaign_id = %payload.campaign_id,
        from = %payload.from_time,
        to = %payload.to_time,
        "Received pool registration"
    );

    state
        .db
        .register_pool(payload.chain_id, payload.pool)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not register pool".into(),
            cause: Some(cause),
        })?;

    state
        .db
        .upsert_indexing_task(
            payload.chain_id,
            payload.pool,
            payload.campaign_id,
            payload.from_time,
            payload.to_time,
        )
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not upsert indexing task".into(),
            cause: Some(cause),
        })?;

    tracing::info!(chain_id = payload.chain_id, pool = %payload.pool, "Pool registered");

    Ok(StatusCode::OK)
}
