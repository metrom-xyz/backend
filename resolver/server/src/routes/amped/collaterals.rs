use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::unwrap_or_api_error;
use metrom_resolver_commons::AmpedCollateral;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: HashSet<i32>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for chain_id in body.into_iter() {
        let chain_resolvers = &unwrap_or_api_error!(
            call_context.get(&chain_id),
            "Unsupported chain with id {chain_id}"
        )
        .resolvers;

        futures.push(
            unwrap_or_api_error!(
                chain_resolvers.amped.as_ref(),
                "No Amped deployment on chain with id {chain_id}"
            )
            .resolve_collaterals(&chain_resolvers.prices),
        );
    }

    let mut collaterals: HashMap<i32, HashMap<Address, AmpedCollateral>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_collaterals) =
            unwrap_or_api_error!(result, "Could not resolve collaterals");
        collaterals
            .entry(chain_id)
            .or_default()
            .extend(resolved_collaterals.into_iter());
    }

    Ok(warp::reply::json(&collaterals))
}
