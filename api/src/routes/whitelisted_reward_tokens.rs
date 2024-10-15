use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{Address, U256};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    error::{ApiError, GetWhitelistedRewardTokensError},
    types::CallContext,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub chain_id: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistedRewardToken {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: i32,
    pub usd_price: f64,
    pub minimum_rate: U256,
}

pub async fn get_whitelisted_reward_tokens(
    call_context: Arc<CallContext>,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let whitelisted_token_minimum_rates = call_context
        .metrom_subgraph_clients
        .iter()
        .find(|client| client.chain_id == query.chain_id)
        .ok_or(warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
            query.chain_id,
            GetWhitelistedRewardTokensError::SubgraphClient,
        )))?
        .fetch_whitelisted_reward_tokens()
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
                query.chain_id,
                GetWhitelistedRewardTokensError::FetchWhitelistedRewardTokens(err),
            ))
        })?;

    if whitelisted_token_minimum_rates.is_empty() {
        return Ok(warp::reply::json::<Vec<()>>(&vec![]));
    }

    let mut whitelisted_token_minimum_rates =
        whitelisted_token_minimum_rates
            .into_iter()
            .fold(HashMap::new(), |mut acc, token| {
                acc.insert(token.token_address, token.minimum_rate);
                acc
            });

    let addresses_by_chain = whitelisted_token_minimum_rates.keys().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, address| {
            acc.entry(query.chain_id).or_default().insert(*address);
            acc
        },
    );
    let resolved_tokens = call_context
        .resolver
        .resolve_tokens(addresses_by_chain, true)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
                query.chain_id,
                GetWhitelistedRewardTokensError::ResolveTokens(err),
            ))
        })?
        .remove(&query.chain_id)
        .ok_or(warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
            query.chain_id,
            GetWhitelistedRewardTokensError::MissingResolvedTokens,
        )))?;

    let mut tokens = vec![];
    for (address, token) in resolved_tokens.into_iter() {
        let usd_price =
            token
                .usd_price
                .ok_or(warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
                    query.chain_id,
                    GetWhitelistedRewardTokensError::NoUsdPrice(address),
                )))?;

        let minimum_rate =
            whitelisted_token_minimum_rates
                .remove(&address)
                .ok_or(warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
                    query.chain_id,
                    GetWhitelistedRewardTokensError::NoMinimumRate(address),
                )))?;

        tokens.push(WhitelistedRewardToken {
            address,
            symbol: token.symbol,
            name: token.name,
            decimals: token.decimals,
            usd_price,
            minimum_rate,
        });
    }

    Ok(warp::reply::json(&tokens))
}
