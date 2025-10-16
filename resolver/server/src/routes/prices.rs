use std::{collections::HashMap, sync::Arc};

use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address},
    unwrap_or_api_error,
};
use reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, addresses) in chains.into_iter() {
            futures.push(
                unwrap_or_api_error!(
                    call_context.by_chain_type_and_id(chain_type, chain_id),
                    StatusCode::BAD_REQUEST,
                    "Unsupported chain with type {chain_type} and id {chain_id}"
                )
                .resolvers
                .prices
                .resolve(
                    addresses.into_iter().collect(),
                    &call_context.coingecko_resolver,
                    &call_context.defillama_resolver,
                )
                .map_ok(move |prices| (chain_type, chain_id, prices)),
            );
        }
    }

    let mut prices: ByChainTypeAndId<HashMap<Address, f64>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_prices) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve prices"
        );
        prices
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_prices.into_iter());
    }

    Ok(warp::reply::json(&prices))
}
