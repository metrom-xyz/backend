use std::{collections::HashMap, sync::Arc};

use alloy::{primitives::U256, sol_types::SolCall};
use metrom_chain_adapter_commons::{UpdateWhitelistedTokenRatesRequestBody, WhitelistedTokenRates};
use metrom_commons::{types::address::Address, unwrap_or_api_error};
use reqwest::StatusCode;
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{
    types::{
        context::CallContext,
        contracts::{
            Metrom::{minimumFeeTokenRateCall, minimumRewardTokenRateCall},
            Multicall3::Call3,
        },
    },
    utils::decode_vector_query,
};

#[derive(Deserialize)]
pub struct FetchTokensMetadataQuery {
    addresses: String,
}

pub async fn fetch_metadata(
    call_context: Arc<CallContext>,
    chain_id: i32,
    query: FetchTokensMetadataQuery,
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

    let tokens = unwrap_or_api_error!(
        chain_context
            .resolvers
            .tokens
            .resolve(addresses.clone())
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve ERC20 tokens in chain with id {chain_id} for addresses {addresses:?}"
    );

    Ok(warp::reply::json(&tokens))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchWhitelistedTokenRatesQuery {
    reward_token_addresses: String,
    fee_token_addresses: String,
}

pub async fn fetch_whitelisted_token_rates(
    call_context: Arc<CallContext>,
    chain_id: i32,
    query: FetchWhitelistedTokenRatesQuery,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.chain_context.get(&chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with id {chain_id}"
    );

    let reward_token_addresses = unwrap_or_api_error!(
        decode_vector_query(query.reward_token_addresses.clone()),
        StatusCode::BAD_REQUEST,
        "Could not decode reward token addresses {} in query",
        query.reward_token_addresses
    );
    let fee_token_addresses = unwrap_or_api_error!(
        decode_vector_query(query.fee_token_addresses.clone()),
        StatusCode::BAD_REQUEST,
        "Could not decode fee token addresses {} in query",
        query.fee_token_addresses
    );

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

    let raw_current_rates = unwrap_or_api_error!(
        chain_context
            .multicall3
            .aggregate3(current_rate_calls)
            .call()
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not fetch current rates using multicall"
    );
    let mut raw_current_rates = raw_current_rates.into_iter();

    let mut reward_token_rates: HashMap<Address, U256> = HashMap::new();
    for address in reward_token_addresses.into_iter() {
        let response = unwrap_or_api_error!(
            raw_current_rates.next(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "No encoded response"
        );
        let current_rate = unwrap_or_api_error!(
            minimumRewardTokenRateCall::abi_decode_returns_validate(&response.returnData),
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not ABI-decode rates response"
        );

        reward_token_rates.insert(address.into(), current_rate);
    }

    let mut fee_token_rates: HashMap<Address, U256> = HashMap::new();
    for address in fee_token_addresses.into_iter() {
        let response = unwrap_or_api_error!(
            raw_current_rates.next(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "No encoded response"
        );
        let current_rate = unwrap_or_api_error!(
            minimumFeeTokenRateCall::abi_decode_returns_validate(&response.returnData),
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not ABI-decode rates response"
        );

        fee_token_rates.insert(address.into(), current_rate);
    }

    Ok(warp::reply::json(&WhitelistedTokenRates {
        reward_tokens: reward_token_rates,
        fee_tokens: fee_token_rates,
    }))
}

pub async fn update_whitelisted_token_rates(
    call_context: Arc<CallContext>,
    chain_id: i32,
    body: UpdateWhitelistedTokenRatesRequestBody,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.chain_context.get(&chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with id {chain_id}"
    );

    unwrap_or_api_error!(
        chain_context
            .tx_manager
            .update_token_rates(body.reward_tokens, body.fee_tokens)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not broadcast the whitelisted token rate updates transaction on-chain"
    );

    Ok(warp::reply::reply())
}
