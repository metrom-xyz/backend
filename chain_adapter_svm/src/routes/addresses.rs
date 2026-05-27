use std::{collections::HashMap, sync::Arc};

use anchor_lang::prelude::Pubkey;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use metrom_commons::http::ApiError;
use reqwest::StatusCode;
use serde::Deserialize;

use crate::{routes::decode_pubkey_query, types::context::CallContext};

#[derive(Deserialize)]
pub struct FetchIsContractBatchQuery {
    addresses: String,
}

pub async fn fetch_is_contract_batch(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Query(query): Query<FetchIsContractBatchQuery>,
) -> Result<Json<HashMap<Pubkey, bool>>, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let pubkeys = decode_pubkey_query(&query.addresses, "address")?;

    let resolved = chain_context
        .resolvers
        .addresses
        .resolve_is_contract(pubkeys)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not resolve is-contract flags on chain with id {chain_id}"),
            cause: Some(cause),
        })?;

    Ok(Json(resolved))
}
