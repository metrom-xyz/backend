use std::collections::HashMap;

use metrom_commons::types::{Address, BigDecimal, BigUint};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    error::{ApiError, GetWhitelistedRewardTokensError},
    types::CallContext,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetWhitelistedRewardTokensQuery {
    pub chain_id: BigUint,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistedRewardToken {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
    pub price: BigDecimal,
    pub minimum_rate: BigUint,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistedRewardTokens {
    pub tokens: Vec<WhitelistedRewardToken>,
}

// TODO: these tokens are fetched from the subgraph, but the API service also
// has configured whitelisted reward tokens in its config, so we could use
// this API to print out a warning in case stuff is not synced between the
// blockchain and here
pub async fn get_whitelisted_reward_tokens(
    call_context: CallContext,
    query: GetWhitelistedRewardTokensQuery,
) -> Result<impl Reply, Rejection> {
    let subgraph_client = call_context
        .metrom_subgraph_clients
        .get(&query.chain_id)
        .ok_or(warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
            query.chain_id.clone(),
            GetWhitelistedRewardTokensError::SubgraphClient,
        )))?;

    let mut whitelisted_token_minimum_rates = subgraph_client
        .fetch_whitelisted_reward_tokens()
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
                query.chain_id.clone(),
                GetWhitelistedRewardTokensError::FetchWhitelistedRewardTokens(err),
            ))
        })?
        .into_iter()
        .fold(HashMap::new(), |mut acc, token| {
            acc.insert(token.token_address, token.minimum_rate);
            acc
        });

    let whitelisted_token_addresses = whitelisted_token_minimum_rates.keys().cloned().collect();
    let whitelisted_tokens = call_context
        .db
        .get_priced_token_infos(
            &query.chain_id,
            whitelisted_token_addresses,
            call_context.stale_measurements_limit,
        )
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
                query.chain_id.clone(),
                GetWhitelistedRewardTokensError::GetPricedTokenInfos(err),
            ))
        })?;

    let mut tokens = vec![];
    for whitelisted_token in whitelisted_tokens.into_iter() {
        let minimum_rate = whitelisted_token_minimum_rates
            .remove(&whitelisted_token.address)
            .ok_or(warp::reject::custom(ApiError::GetWhitelistedRewardTokens(
                query.chain_id.clone(),
                GetWhitelistedRewardTokensError::NoMinimumRate(whitelisted_token.address),
            )))?;

        tokens.push(WhitelistedRewardToken {
            address: whitelisted_token.address,
            symbol: whitelisted_token.symbol,
            name: whitelisted_token.name,
            decimals: whitelisted_token.decimals,
            price: whitelisted_token.price,
            minimum_rate,
        });
    }

    Ok(warp::reply::json(&WhitelistedRewardTokens { tokens }))
}
