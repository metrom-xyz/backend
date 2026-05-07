use std::{collections::HashMap, sync::Arc};

use alloy::primitives::U256;
use anchor_lang::prelude::Pubkey;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use futures::{FutureExt, StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_chain_adapter_commons::{
    Token, UpdateWhitelistedTokenRatesRequestBody, WhitelistedTokenRates,
};
use metrom_commons::{
    http::ApiError, types::address::Address, utils::decode_vector_query,
};
use serde::Deserialize;

use crate::{
    metrom::{self, accounts},
    types::context::CallContext,
};

#[derive(Deserialize)]
pub struct FetchTokensMetadataQuery {
    addresses: String,
}

pub async fn fetch_metadata(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Query(query): Query<FetchTokensMetadataQuery>,
) -> Result<Json<HashMap<Pubkey, Token>>, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let addresses = decode_vector_query::<Pubkey>(query.addresses).map_err(|cause| ApiError {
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

    let reward_token_pubkeys =
        decode_vector_query::<Pubkey>(query.reward_token_addresses.clone()).map_err(|cause| {
            ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "Could not decode reward token addresses {} in query",
                    query.reward_token_addresses
                ),
                cause: Some(cause.into()),
            }
        })?;
    let fee_token_pubkeys = decode_vector_query::<Pubkey>(query.fee_token_addresses.clone())
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Could not decode fee token addresses {} in query",
                query.fee_token_addresses
            ),
            cause: Some(cause.into()),
        })?;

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
        let (rewards, pubkey, rate) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not fetch rates".into(),
            cause: Some(cause.into()),
        })?;
        let address = Address::B256(pubkey.as_array().into());

        if rewards {
            reward_token_rates.insert(address, rate.minimum_rate.try_into().unwrap());
        } else {
            fee_token_rates.insert(address, rate.minimum_rate.try_into().unwrap());
        }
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
) -> Result<Json<HashMap<Pubkey, U256>>, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    let addresses = decode_vector_query::<Pubkey>(query.addresses).map_err(|cause| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "Could not decode addresses query".into(),
        cause: Some(cause.into()),
    })?;

    if addresses.is_empty() {
        return Ok(Json(HashMap::new()));
    }

    // SPL `burn` instruction decreases `mint.supply` directly, so the on-chain
    // supply already reflects circulating tokens — no per-burn-address
    // subtraction is needed. Per-mint failures are logged and skipped so that
    // one bad mint doesn't take down the whole batch.
    let mut futures = FuturesUnordered::new();
    for pubkey in &addresses {
        let pubkey = *pubkey;
        let rpc_client = chain_context.rpc_client.clone();
        futures.push(async move {
            let amount = rpc_client.get_token_supply(&pubkey).await?;
            let supply: U256 = amount
                .amount
                .parse()
                .map_err(|err| anyhow::anyhow!("Invalid supply amount {}: {err:?}", amount.amount))?;
            anyhow::Ok((pubkey, supply))
        });
    }

    let mut out: HashMap<Pubkey, U256> = HashMap::new();
    while let Some(result) = futures.next().await {
        match result {
            Ok((pubkey, supply)) => {
                out.insert(pubkey, supply);
            }
            Err(err) => {
                tracing::warn!("Could not fetch token mint supply, skipping: {err:?}");
            }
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
