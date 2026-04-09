use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::U256;
use anchor_lang::prelude::Pubkey;
use futures::{FutureExt, StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_chain_adapter_commons::{UpdateWhitelistedTokenRatesRequestBody, WhitelistedTokenRates};
use metrom_commons::{types::address::Address, unwrap_or_api_error, utils::decode_vector_query};
use reqwest::StatusCode;
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{
    metrom::{self, accounts},
    types::context::CallContext,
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

    let reward_token_pubkeys: HashSet<Pubkey> = unwrap_or_api_error!(
        decode_vector_query(query.reward_token_addresses.clone()),
        StatusCode::BAD_REQUEST,
        "Could not decode reward token addresses {} in query",
        query.reward_token_addresses
    );
    let fee_token_pubkeys: HashSet<Pubkey> = unwrap_or_api_error!(
        decode_vector_query(query.fee_token_addresses.clone()),
        StatusCode::BAD_REQUEST,
        "Could not decode fee token addresses {} in query",
        query.fee_token_addresses
    );

    let mut current_rate_futures = FuturesUnordered::new();

    for pubkey in &reward_token_pubkeys {
        let (pda, _) = Pubkey::find_program_address(
            &[b"minimum_reward_token_rate", pubkey.as_ref()],
            &metrom::ID,
        );

        current_rate_futures.push(
            chain_context
                .metrom
                .account::<accounts::MinimumTokenRate>(pda)
                .map_ok(|rate| (true, *pubkey, rate))
                .boxed(),
        );
    }

    for pubkey in &fee_token_pubkeys {
        let (pda, _) = Pubkey::find_program_address(
            &[b"minimum_fee_token_rate", pubkey.as_ref()],
            &metrom::ID,
        );

        current_rate_futures.push(
            chain_context
                .metrom
                .account::<accounts::MinimumTokenRate>(pda)
                .map_ok(|rate| (false, *pubkey, rate))
                .boxed(),
        );
    }

    let mut reward_token_rates: HashMap<Address, U256> = HashMap::new();
    let mut fee_token_rates: HashMap<Address, U256> = HashMap::new();
    while let Some(result) = current_rate_futures.next().await {
        let (rewards, pubkey, rate) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not fetch rates"
        );
        let address = Address::B256(pubkey.as_array().into());

        if rewards {
            reward_token_rates.insert(address, rate.minimum_rate.try_into().unwrap());
        } else {
            fee_token_rates.insert(address, rate.minimum_rate.try_into().unwrap());
        }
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
