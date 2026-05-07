use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path, State},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType, serde::SerdeU256},
};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::types::call_context::CallContext;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeeToken {
    /// The token address
    pub address: Address,
    /// The token symbol
    pub symbol: String,
    /// The token name
    pub name: String,
    /// The token decimals
    pub decimals: i32,
    /// The token USD price
    pub usd_price: f64,
    #[schema(value_type = String, example = "1000000")]
    /// The token minimum rate
    pub minimum_rate: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// The allowed fee tokens
    pub tokens: Vec<FeeToken>,
}

/// Gets valid fee tokens.
///
/// Given a chain id, gets all the whitelisted fee tokens that can
/// be used in that chain in order to create a Metrom points based campaign,
/// including the minimum hourly rate that must be provided.
#[utoipa::path(
    get,
    operation_id = "get-fee-tokens-v2",
    path = "/fee-tokens/{chainType}/{chainId}",
    tag = "Fees",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
    ),
    responses(
        (status = 200, description = "A list of whitelisted fee tokens on the target chain.", body = Response)
    )
)]
pub async fn get_fee_tokens(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id)): Path<(ChainType, i32)>,
) -> Result<Json<Response>, ApiError> {
    let chain_context = call_context
        .chain_context_by_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and {chain_id}"),
            cause: Some(cause),
        })?;

    let metrom_data_source = chain_context
        .data_sources
        .try_get_metrom(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "No Metrom data source".into(),
            cause: Some(cause.into()),
        })?;

    let fee_token_minimum_rates = metrom_data_source
        .fetch_whitelisted_fee_tokens()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not fetch fee tokens in chain with id {chain_id}"),
            cause: Some(cause.into()),
        })?;

    if fee_token_minimum_rates.is_empty() {
        return Ok(Json(Response { tokens: vec![] }));
    }

    let mut fee_token_minimum_rates =
        fee_token_minimum_rates
            .into_iter()
            .fold(HashMap::new(), |mut acc, token| {
                acc.insert(token.address, token.minimum_rate);
                acc
            });

    let selector = fee_token_minimum_rates.keys().fold(
        HashMap::new(),
        |mut acc: ByChainTypeAndId<HashSet<Address>>, address| {
            acc.entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default()
                .insert(*address);
            acc
        },
    );
    let mut tokens = call_context
        .resolver
        .resolve_priced_tokens(selector)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve priced tokens in chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;
    let mut tokens = tokens.remove(&chain_type).ok_or_else(|| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!("Missing resolved priced tokens in chain with type {chain_type}"),
        cause: None,
    })?;
    let tokens = tokens.remove(&chain_id).ok_or_else(|| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!(
            "Missing resolved priced tokens in chain with type {chain_type} and id {chain_id}"
        ),
        cause: None,
    })?;

    let mut fee_tokens = vec![];
    for (address, token) in tokens.into_iter() {
        let minimum_rate = fee_token_minimum_rates
            .remove(&address)
            .ok_or_else(|| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("Could not find minimum rate for fee token {address}"),
                cause: None,
            })?;

        fee_tokens.push(FeeToken {
            address,
            symbol: token.symbol,
            name: token.name,
            decimals: token.decimals,
            usd_price: token.usd_price,
            minimum_rate: minimum_rate.into(),
        });
    }

    Ok(Json(Response { tokens: fee_tokens }))
}
