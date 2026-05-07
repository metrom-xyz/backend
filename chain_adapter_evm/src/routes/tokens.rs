use std::{collections::HashMap, sync::Arc};

use alloy::{
    primitives::{Address, U256},
    sol_types::SolCall,
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use metrom_chain_adapter_commons::{
    Token, UpdateWhitelistedTokenRatesRequestBody, WhitelistedTokenRates,
};
use metrom_commons::{http::ApiError, utils::decode_vector_query};
use serde::Deserialize;

use crate::types::{
    context::CallContext,
    contracts::{
        Metrom::{minimumFeeTokenRateCall, minimumRewardTokenRateCall},
        Multicall3::Call3,
    },
};

#[derive(Deserialize)]
pub struct FetchTokensMetadataQuery {
    addresses: String,
}

pub async fn fetch_metadata(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Query(query): Query<FetchTokensMetadataQuery>,
) -> Result<Json<HashMap<Address, Token>>, ApiError> {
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

    let tokens = chain_context
        .resolvers
        .tokens
        .resolve(addresses.clone())
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve ERC20 tokens in chain with id {chain_id} for addresses {addresses:?}"
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(tokens))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchWhitelistedTokenRatesQuery {
    reward_token_addresses: String,
    fee_token_addresses: String,
}

pub async fn fetch_whitelisted_token_rates(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Query(query): Query<FetchWhitelistedTokenRatesQuery>,
) -> Result<Json<WhitelistedTokenRates>, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let reward_token_addresses =
        decode_vector_query::<Address>(query.reward_token_addresses.clone()).map_err(|cause| {
            ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "Could not decode reward token addresses {} in query",
                    query.reward_token_addresses
                ),
                cause: Some(cause.into()),
            }
        })?;
    let fee_token_addresses = decode_vector_query::<Address>(query.fee_token_addresses.clone())
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Could not decode fee token addresses {} in query",
                query.fee_token_addresses
            ),
            cause: Some(cause.into()),
        })?;

    let mut current_rate_calls = vec![];

    for address in reward_token_addresses.iter() {
        current_rate_calls.push(Call3 {
            target: *chain_context.metrom.address(),
            callData: minimumRewardTokenRateCall::new((*address,))
                .abi_encode()
                .into(),
            allowFailure: false,
        });
    }

    for address in fee_token_addresses.iter() {
        current_rate_calls.push(Call3 {
            target: *chain_context.metrom.address(),
            callData: minimumFeeTokenRateCall::new((*address,))
                .abi_encode()
                .into(),
            allowFailure: false,
        });
    }

    let raw_current_rates = chain_context
        .multicall3
        .aggregate3(current_rate_calls)
        .call()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not fetch current rates using multicall".into(),
            cause: Some(cause.into()),
        })?;
    let mut raw_current_rates = raw_current_rates.into_iter();

    let mut reward_token_rates: HashMap<metrom_commons::types::address::Address, U256> =
        HashMap::new();
    for address in reward_token_addresses.into_iter() {
        let response = raw_current_rates.next().ok_or_else(|| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "No encoded response".into(),
            cause: None,
        })?;
        let current_rate = minimumRewardTokenRateCall::abi_decode_returns_validate(
            &response.returnData,
        )
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not ABI-decode rates response".into(),
            cause: Some(cause.into()),
        })?;

        reward_token_rates.insert(address.into(), current_rate);
    }

    let mut fee_token_rates: HashMap<metrom_commons::types::address::Address, U256> =
        HashMap::new();
    for address in fee_token_addresses.into_iter() {
        let response = raw_current_rates.next().ok_or_else(|| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "No encoded response".into(),
            cause: None,
        })?;
        let current_rate = minimumFeeTokenRateCall::abi_decode_returns_validate(
            &response.returnData,
        )
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not ABI-decode rates response".into(),
            cause: Some(cause.into()),
        })?;

        fee_token_rates.insert(address.into(), current_rate);
    }

    Ok(Json(WhitelistedTokenRates {
        reward_tokens: reward_token_rates,
        fee_tokens: fee_token_rates,
    }))
}

pub async fn update_whitelisted_token_rates(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Json(body): Json<UpdateWhitelistedTokenRatesRequestBody>,
) -> Result<StatusCode, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    chain_context
        .tx_manager
        .update_token_rates(body.reward_tokens, body.fee_tokens)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not broadcast the whitelisted token rate updates transaction on-chain"
                .into(),
            cause: Some(cause.into()),
        })?;

    Ok(StatusCode::OK)
}
