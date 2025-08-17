use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_chain_adapter_client::Token;
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address},
    unwrap_or_api_error,
};
use metrom_resolver_commons::ResolveTokensQuery;
use serde::Serialize;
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

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: ResolveTokensQuery,
    body: ByChainTypeAndId<Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, addresses) in chains.into_iter() {
            futures.push(
                unwrap_or_api_error!(
                    call_context.by_chain_type_and_id(chain_type, chain_id),
                    "Unsupported chain with type {chain_type} and id {chain_id}"
                )
                .chain_adapter_client
                .fetch_tokens_metadata(addresses.into_iter().collect())
                .map_ok(move |res| (chain_type, chain_id, res)),
            );
        }
    }

    let mut tokens: ByChainTypeAndId<HashMap<Address, Token>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_tokens) =
            unwrap_or_api_error!(result, "Could not resolve tokens");
        tokens
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_tokens.into_iter());
    }

    if query
        .with_usd_prices
        .is_none_or(|with_usd_prices| !with_usd_prices)
    {
        Ok(warp::reply::json(&tokens))
    } else {
        let addresses = tokens.iter().fold(
            HashMap::new(),
            |mut acc: ByChainTypeAndId<HashSet<Address>>, (chain_type, tokens)| {
                let by_chain_type = acc.entry(*chain_type).or_default();
                for (chain_id, tokens) in tokens {
                    by_chain_type
                        .entry(*chain_id)
                        .or_default()
                        .extend(tokens.keys());
                }
                acc
            },
        );

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
        for (chain_type, addresses) in addresses.into_iter() {
            for (chain_id, addresses) in addresses.into_iter() {
                futures.push(
                    unwrap_or_api_error!(
                        call_context.by_chain_type_and_id(chain_type, chain_id),
                        "Unsupported chain with id {chain_id}"
                    )
                    .resolvers
                    .prices
                    .resolve(addresses)
                    .map_ok(move |prices| (chain_type, chain_id, prices)),
                );
            }
        }

        let mut tokens_with_usd_price: ByChainTypeAndId<HashMap<Address, TokenWithUsdPrice>> =
            HashMap::new();
        while let Some(result) = futures.next().await {
            let (chain_type, chain_id, resolved_prices) =
                unwrap_or_api_error!(result, "Could not resolve prices");

            let by_chain_type = unwrap_or_api_error!(
                tokens.get_mut(&chain_type),
                "Could not get tokens in chain with type {chain_type}"
            );
            let by_chain_id = unwrap_or_api_error!(
                by_chain_type.remove(&chain_id),
                "Could not get tokens in chain with type {chain_type} and id {chain_id}"
            );

            for (address, token) in by_chain_id.into_iter() {
                let usd_price = resolved_prices.get(&address).copied();
                if usd_price.is_some() {
                    tokens_with_usd_price
                        .entry(chain_type)
                        .or_default()
                        .entry(chain_id)
                        .or_default()
                        .insert(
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
