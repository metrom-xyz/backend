use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::unwrap_or_api_error;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::types::CallContext;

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
    body: HashMap<i32, Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        futures.push(
            unwrap_or_api_error!(
                call_context.get(&chain_id),
                "Unsupported chain with id {chain_id}"
            )
            .resolvers
            .tokens
            .resolve(addresses.into_iter().collect()),
        );
    }

    let mut tokens = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_tokens) = unwrap_or_api_error!(result, "Could not resolve tokens");
        tokens.insert(chain_id, resolved_tokens);
    }

    if query
        .with_usd_prices
        .is_none_or(|with_usd_prices| !with_usd_prices)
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
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.get(&chain_id),
                "Unsupported chain with id {chain_id}"
            )
            .resolvers;

            futures.push(chain_resolvers.prices.resolve(addresses));
        }

        let mut tokens_with_usd_price: HashMap<i32, HashMap<Address, TokenWithUsdPrice>> =
            HashMap::new();
        while let Some(result) = futures.next().await {
            let (chain_id, resolved_prices) =
                unwrap_or_api_error!(result, "Could not resolve prices");

            let tokens_in_chain = unwrap_or_api_error!(
                tokens.remove(&chain_id),
                "Could not resolve tokens in chain with id {chain_id}"
            );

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
