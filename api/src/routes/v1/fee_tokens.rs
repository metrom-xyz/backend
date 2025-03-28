use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use metrom_commons::{
    unwrap_or_api_error,
    utoipa::{UtoipaAddress, UtoipaU256},
};
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::types::CallContext;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeeToken {
    pub address: UtoipaAddress,
    pub symbol: String,
    pub name: String,
    pub decimals: i32,
    pub usd_price: f64,
    pub minimum_rate: UtoipaU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub tokens: Vec<FeeToken>,
}

/// Gets valid fee tokens.
///
/// Given a chain id, gets all the whitelisted fee tokens that can
/// be used in that chain in order to create a Metrom points based campaign,
/// including the minimum hourly rate that must be provided.
#[utoipa::path(
    get,
    path = "/fee-tokens/{chainId}",
    tag = "Fees",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
    ),
    responses(
        (status = 200, description = "A list of whitelisted fee tokens on the target chain.", body = Response)
    )
)]
pub async fn get_fee_tokens(
    call_context: Arc<CallContext>,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    let fee_token_minimum_rates = unwrap_or_api_error!(
        unwrap_or_api_error!(
            call_context.chain_context.get(&chain_id),
            "Unsupported chain {chain_id}"
        )
        .metrom_subgraph_client
        .fetch_whitelisted_fee_tokens()
        .await,
        "Could not fetch fee tokens in chain with id {chain_id}"
    );

    if fee_token_minimum_rates.is_empty() {
        return Ok(warp::reply::json(&Response { tokens: vec![] }));
    }

    let mut fee_token_minimum_rates =
        fee_token_minimum_rates
            .into_iter()
            .fold(HashMap::new(), |mut acc, token| {
                acc.insert(token.token_address, token.minimum_rate);
                acc
            });

    let addresses_by_chain = fee_token_minimum_rates.keys().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, address| {
            acc.entry(chain_id).or_default().insert(*address);
            acc
        },
    );
    let mut resolved_tokens = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_priced_tokens(addresses_by_chain)
            .await,
        "Could not resolve priced tokens in chain with id {chain_id}"
    );

    let resolved_tokens = unwrap_or_api_error!(
        resolved_tokens.remove(&chain_id),
        "Missing resolved priced tokens in chain with id {chain_id}"
    );

    let mut fee_tokens = vec![];
    for (address, token) in resolved_tokens.into_iter() {
        let minimum_rate = unwrap_or_api_error!(
            fee_token_minimum_rates.remove(&address),
            "Could not find minimum rate for fee token {address}"
        );

        fee_tokens.push(FeeToken {
            address: address.into(),
            symbol: token.symbol,
            name: token.name,
            decimals: token.decimals,
            usd_price: token.usd_price,
            minimum_rate: minimum_rate.into(),
        });
    }

    Ok(warp::reply::json(&Response { tokens: fee_tokens }))
}
