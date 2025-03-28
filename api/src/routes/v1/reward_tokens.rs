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
pub struct RewardToken {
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
    pub tokens: Vec<RewardToken>,
}

/// Gets valid reward tokens.
///
/// Given a chain id, gets all the whitelisted reward tokens that can
/// be used in that chain in order to create a Metrom campaign, including
/// the minimum hourly rate that must be provided.
#[utoipa::path(
    get,
    path = "/reward-tokens/{chainId}",
    tag = "Rewards",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
    ),
    responses(
        (status = 200, description = "A list of whitelisted reward tokens on the target chain.", body = Response)
    )
)]
pub async fn get_reward_tokens(
    call_context: Arc<CallContext>,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.chain_context.get(&chain_id),
        "Unsupported chain with id {chain_id}"
    );

    let reward_token_minimum_rates = unwrap_or_api_error!(
        chain_context
            .metrom_subgraph_client
            .fetch_whitelisted_reward_tokens()
            .await,
        "Could not fetch reward token minimum rates in chain with id {chain_id}"
    );

    if reward_token_minimum_rates.is_empty() {
        return Ok(warp::reply::json(&Response { tokens: vec![] }));
    }

    let mut reward_token_minimum_rates =
        reward_token_minimum_rates
            .into_iter()
            .fold(HashMap::new(), |mut acc, token| {
                acc.insert(token.token_address, token.minimum_rate);
                acc
            });

    let addresses_by_chain = reward_token_minimum_rates.keys().fold(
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

    let mut reward_tokens = vec![];
    for (address, token) in resolved_tokens.into_iter() {
        let minimum_rate = unwrap_or_api_error!(
            reward_token_minimum_rates.remove(&address),
            "No reward token minimum rate found with address {address}"
        );

        reward_tokens.push(RewardToken {
            address: address.into(),
            symbol: token.symbol,
            name: token.name,
            decimals: token.decimals,
            usd_price: token.usd_price,
            minimum_rate: minimum_rate.into(),
        });
    }

    Ok(warp::reply::json(&Response {
        tokens: reward_tokens,
    }))
}
