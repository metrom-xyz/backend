use std::{collections::HashMap, sync::Arc};

use alloy::primitives::B256;
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    routing::{get, post},
};
use chrono::NaiveDateTime;
use metrom_commons::{http::ApiError, types::address::Address};
use serde::{Deserialize, Serialize};

use crate::db::Db;

pub struct ApiState {
    pub db: Db,
    pub chain_ids: Vec<i32>,
}

#[derive(Deserialize)]
pub struct RegisterPayload {
    pub chain_id: i32,
    pub pool_address: Address,
    pub campaign_id: B256,
    pub from_time: NaiveDateTime,
    pub to_time: NaiveDateTime,
}

#[derive(Serialize)]
pub struct ChainHealth {
    pub active_pools: u64,
    pub paused_pools: u64,
    pub min_indexed_block: i64,
    pub max_indexed_block: i64,
}

pub fn router(state: Arc<ApiState>) -> Router {
    Router::new()
        .route("/v1/register", post(register))
        .route("/v1/health", get(health))
        .with_state(state)
}

async fn health(
    State(state): State<Arc<ApiState>>,
) -> Result<Json<HashMap<i32, ChainHealth>>, ApiError> {
    let mut out: HashMap<i32, ChainHealth> = HashMap::new();
    for chain_id in &state.chain_ids {
        let stats = state.db.chain_stats(*chain_id).await.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not fetch stats for chain {chain_id}"),
            cause: Some(cause),
        })?;
        out.insert(
            *chain_id,
            ChainHealth {
                active_pools: stats.active_pools,
                paused_pools: stats.paused_pools,
                min_indexed_block: stats.min_indexed_block,
                max_indexed_block: stats.max_indexed_block,
            },
        );
    }
    Ok(Json(out))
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

    state
        .db
        .upsert_checkpoint(payload.chain_id, payload.pool_address)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not upsert indexing checkpoint".into(),
            cause: Some(cause),
        })?;

    state
        .db
        .upsert_indexing_task(
            payload.chain_id,
            payload.pool_address,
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

    Ok(StatusCode::OK)
}
