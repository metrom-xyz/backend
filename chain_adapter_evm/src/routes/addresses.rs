use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use metrom_commons::{http::ApiError, utils::decode_vector_query};
use reqwest::StatusCode;
use serde::Deserialize;

use crate::types::context::CallContext;

#[derive(Deserialize)]
pub struct FetchIsContractBatchQuery {
    addresses: String,
}

pub async fn fetch_is_contract_batch(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Query(query): Query<FetchIsContractBatchQuery>,
) -> Result<Json<HashMap<Address, bool>>, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let addresses = decode_vector_query::<Address>(query.addresses).map_err(|cause| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "Could not decode addresses query".into(),
        cause: Some(cause.into()),
    })?;

    let resolved = chain_context
        .resolvers
        .addresses
        .resolve_is_contract(addresses)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not resolve is-contract flags on chain with id {chain_id}"),
            cause: Some(cause.into()),
        })?;

    Ok(Json(resolved))
}
