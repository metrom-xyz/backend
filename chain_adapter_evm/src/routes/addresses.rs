use std::sync::Arc;

use metrom_commons::{unwrap_or_api_error, utils::decode_vector_query};
use reqwest::StatusCode;
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::types::context::CallContext;

#[derive(Deserialize)]
pub struct FetchIsContractBatchQuery {
    addresses: String,
}

pub async fn fetch_is_contract_batch(
    call_context: Arc<CallContext>,
    chain_id: i32,
    query: FetchIsContractBatchQuery,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.chain_context.get(&chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with id {chain_id}"
    );

    let addresses = unwrap_or_api_error!(
        decode_vector_query(query.addresses),
        StatusCode::BAD_REQUEST,
        "Could not decode addresses query"
    );

    let resolved = unwrap_or_api_error!(
        chain_context
            .resolvers
            .addresses
            .resolve_is_contract(addresses)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve is-contract flags on chain with id {chain_id}"
    );

    Ok(warp::reply::json(&resolved))
}
