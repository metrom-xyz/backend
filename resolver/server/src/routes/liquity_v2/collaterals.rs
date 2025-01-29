use std::{collections::{HashMap, HashSet}, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_commons::{convert_map_keys_to_i32, LiquityV2Collateral};
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, PostResolveLiquityV2CollateralsError},
    types::CallContext,
};

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: HashMap<String, HashMap<String, Vec<Address>>>,
) -> Result<impl Reply, Rejection> {
    let body = convert_map_keys_to_i32(body).map_err(|err| {
        tracing::error!("Could not convert body keys to i32: {:?}", err);
        warp::reject::reject()
    })?;

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, brands_and_collaterals) in body.into_iter() {
        let chain_resolvers = &call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ApiError::ResolveLiquityV2Collaterals(
                PostResolveLiquityV2CollateralsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(
            chain_resolvers.liquity_v2s.collaterals.resolve(
                brands_and_collaterals
                    .into_iter()
                    .map(|(brand, collaterals)| {
                        let collaterals: HashSet<Address> = collaterals.into_iter().collect();
                        (brand, collaterals)
                    })
                    .collect(),
                &chain_resolvers.prices,
            ),
        );
    }

    let mut collaterals: HashMap<i32, HashMap<String, HashMap<Address, LiquityV2Collateral>>> =
        HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_collaterals) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolveLiquityV2Collaterals(
                PostResolveLiquityV2CollateralsError::Resolve(err),
            ))
        })?;
        collaterals
            .entry(chain_id)
            .or_default()
            .extend(resolved_collaterals.into_iter());
    }

    Ok(warp::reply::json(&collaterals))
}
