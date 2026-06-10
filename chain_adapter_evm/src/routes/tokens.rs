use std::{collections::HashMap, sync::Arc};

use alloy::{
    primitives::{Address, U256, address},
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
        Erc20::{balanceOfCall, totalSupplyCall},
        Metrom::{minimumFeeTokenRateCall, minimumRewardTokenRateCall},
        Multicall3::Call3,
    },
};

/// Burn-address balances are subtracted from `totalSupply` to derive
/// circulating supply. Mirrors `data_sources::traits::fungible_assets::DEFAULT_BLACKLISTED_ADDRESSES`
/// for EVM (B160) entries.
const BURN_ADDRESSES: [Address; 2] = [
    address!("0000000000000000000000000000000000000000"),
    address!("000000000000000000000000000000000000dead"),
];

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
            cause: Some(cause),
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
            message: format!("Could not fetch current rates using multicall on chain {chain_id}"),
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

#[derive(Deserialize)]
pub struct FetchCirculatingSuppliesQuery {
    addresses: String,
}

pub async fn fetch_circulating_supplies(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Query(query): Query<FetchCirculatingSuppliesQuery>,
) -> Result<Json<HashMap<metrom_commons::types::address::Address, U256>>, ApiError> {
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

    if addresses.is_empty() {
        return Ok(Json(HashMap::new()));
    }

    // Per address: 1 `totalSupply()` + N `balanceOf(burn_addr)` calls,
    // batched in a single Multicall3 `aggregate3` call. `allowFailure: true`
    // so a single broken token (e.g. non-standard / reverting `totalSupply`)
    // doesn't take down the rest of the batch — failing tokens are simply
    // omitted from the response.
    let addresses: Vec<Address> = addresses.into_iter().collect();
    let calls_per_token = 1 + BURN_ADDRESSES.len();
    let mut calls = Vec::with_capacity(addresses.len() * calls_per_token);
    for token in addresses.iter() {
        calls.push(Call3 {
            target: *token,
            callData: totalSupplyCall::new(()).abi_encode().into(),
            allowFailure: true,
        });
        for burn in BURN_ADDRESSES.iter() {
            calls.push(Call3 {
                target: *token,
                callData: balanceOfCall::new((*burn,)).abi_encode().into(),
                allowFailure: true,
            });
        }
    }

    let raw_results = chain_context
        .multicall3
        .aggregate3(calls)
        .call()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not fetch circulating supplies using multicall on chain {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    if raw_results.len() != addresses.len() * calls_per_token {
        return Err(ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Multicall returned {} results, expected {}",
                raw_results.len(),
                addresses.len() * calls_per_token,
            ),
            cause: None,
        });
    }

    let mut iter = raw_results.into_iter();
    let mut out: HashMap<metrom_commons::types::address::Address, U256> = HashMap::new();
    'tokens: for token in addresses {
        let total_supply_response = iter.next().ok_or_else(|| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Missing totalSupply response".into(),
            cause: None,
        })?;

        if !total_supply_response.success {
            tracing::warn!("totalSupply() reverted for token {token}, skipping");
            // skip this token's burn-balance results
            for _ in BURN_ADDRESSES.iter() {
                iter.next();
            }
            continue 'tokens;
        }

        let mut circulating = match totalSupplyCall::abi_decode_returns_validate(
            &total_supply_response.returnData,
        ) {
            Ok(value) => value,
            Err(err) => {
                tracing::warn!(
                    "Could not ABI-decode totalSupply for token {token}, skipping: {err:?}"
                );
                for _ in BURN_ADDRESSES.iter() {
                    iter.next();
                }
                continue 'tokens;
            }
        };

        let mut all_burns_ok = true;
        for burn in BURN_ADDRESSES.iter() {
            let response = match iter.next() {
                Some(r) => r,
                None => {
                    return Err(ApiError {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        message: format!("Missing balanceOf response for burn {burn}"),
                        cause: None,
                    });
                }
            };
            if !response.success {
                tracing::warn!(
                    "balanceOf({burn}) reverted for token {token}, skipping token"
                );
                all_burns_ok = false;
                continue;
            }
            let burn_balance =
                match balanceOfCall::abi_decode_returns_validate(&response.returnData) {
                    Ok(value) => value,
                    Err(err) => {
                        tracing::warn!(
                            "Could not ABI-decode balanceOf({burn}) for token {token}, skipping token: {err:?}"
                        );
                        all_burns_ok = false;
                        continue;
                    }
                };
            circulating = circulating.saturating_sub(burn_balance);
        }

        if all_burns_ok {
            out.insert(token.into(), circulating);
        }
    }

    Ok(Json(out))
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

    let tx_manager = chain_context
        .tx_manager
        .as_ref()
        .ok_or_else(|| ApiError {
            status: StatusCode::FORBIDDEN,
            message: format!("Chain with id {chain_id} is configured as read-only"),
            cause: None,
        })?;

    tx_manager
        .update_token_rates(body.reward_tokens, body.fee_tokens)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not broadcast the whitelisted token rate updates transaction on-chain"
                .into(),
            cause: Some(cause),
        })?;

    Ok(StatusCode::OK)
}
