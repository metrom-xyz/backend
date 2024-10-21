use std::sync::Arc;

use alloy::primitives::{
    map::{HashMap, HashSet},
    Address,
};
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_resolver_commons::convert_map_keys_to_i32;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, PostResolveTokensError},
    types::CallContext,
};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TokenWithUsdPrice {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    with_usd_prices: Option<bool>,
}

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: Query,
    body: HashMap<String, Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let body = convert_map_keys_to_i32(body).map_err(|err| {
        tracing::error!("Could not convert body keys to i32: {:?}", err);
        warp::reject::reject()
    })?;

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        futures.push(
            call_context
                .get(&chain_id)
                .ok_or(warp::reject::custom(ApiError::ResolveTokens(
                    PostResolveTokensError::UnsupportedChain(chain_id),
                )))?
                .resolvers
                .tokens
                .resolve(addresses.into_iter().collect()),
        );
    }

    let mut tokens = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_tokens) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolveTokens(PostResolveTokensError::Resolve(
                err,
            )))
        })?;
        tokens.insert(chain_id, resolved_tokens);
    }

    if query
        .with_usd_prices
        .map(|with_usd_prices| !with_usd_prices)
        .unwrap_or(true)
    {
        Ok(warp::reply::json(&tokens))
    } else {
        let addresses = tokens.iter().fold(
            HashMap::new(),
            |mut acc: HashMap<i32, HashSet<Address>>, (chain_id, tokens)| {
                acc.entry(*chain_id).or_default().extend(tokens.keys());
                acc
            },
        );

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
        for (chain_id, addresses) in addresses.into_iter() {
            let chain_resolvers = &call_context
                .get(&chain_id)
                .ok_or(warp::reject::custom(ApiError::ResolveTokens(
                    PostResolveTokensError::UnsupportedChain(chain_id),
                )))?
                .resolvers;

            futures.push(chain_resolvers.prices.resolve(addresses));
        }

        let mut tokens_with_usd_price: HashMap<i32, HashMap<Address, TokenWithUsdPrice>> =
            HashMap::new();
        while let Some(result) = futures.next().await {
            let (chain_id, resolved_prices) = result.map_err(|err| {
                warp::reject::custom(ApiError::ResolveTokens(
                    PostResolveTokensError::ResolvePrices(err),
                ))
            })?;

            let tokens_in_chain = tokens.remove(&chain_id).ok_or(ApiError::ResolveTokens(
                PostResolveTokensError::MissingChainId(chain_id),
            ))?;

            for (address, token) in tokens_in_chain.into_iter() {
                let usd_price = resolved_prices.get(&address).copied();
                if usd_price.is_some() {
                    tokens_with_usd_price.entry(chain_id).or_default().insert(
                        address,
                        TokenWithUsdPrice {
                            decimals: token.decimals,
                            symbol: token.symbol,
                            name: token.name,
                            usd_price,
                        },
                    );
                }
            }
        }

        Ok(warp::reply::json(&tokens_with_usd_price))
    }
}
