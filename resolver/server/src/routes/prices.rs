use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, PostResolvePricesError},
    types::CallContext,
};

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: HashMap<i32, Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        futures.push(
            call_context
                .get(&chain_id)
                .ok_or(warp::reject::custom(ApiError::ResolvePrices(
                    PostResolvePricesError::UnsupportedChain(chain_id),
                )))?
                .resolvers
                .prices
                .resolve(addresses.into_iter().collect()),
        );
    }

    let mut prices = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_prices) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolvePrices(PostResolvePricesError::Resolve(
                err,
            )))
        })?;
        prices.insert(chain_id, resolved_prices);
    }

    Ok(warp::reply::json(&prices))
}
