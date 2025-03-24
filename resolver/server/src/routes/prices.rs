use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::unwrap_or_api_error;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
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
            .prices
            .resolve(addresses.into_iter().collect()),
        );
    }

    let mut prices = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_prices) = unwrap_or_api_error!(result, "Could not resolve prices");
        prices.insert(chain_id, resolved_prices);
    }

    Ok(warp::reply::json(&prices))
}
