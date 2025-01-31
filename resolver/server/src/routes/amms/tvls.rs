use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, PostResolveAmmPoolTvlsError},
    types::CallContext,
};

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: HashMap<i32, Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        let chain_resolvers = &call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ApiError::ResolveAmmPoolTvls(
                PostResolveAmmPoolTvlsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(chain_resolvers.amms.resolve_pools(
            addresses.into_iter().collect(),
            &chain_resolvers.prices,
            true,
        ));
    }

    let mut tvls: HashMap<i32, HashMap<Address, f64>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_pools) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolveAmmPoolTvls(
                PostResolveAmmPoolTvlsError::Resolve(err),
            ))
        })?;

        let mut resolved_tvls = HashMap::new();
        for (address, pool) in resolved_pools.into_iter() {
            if let Some(usd_tvl) = pool.usd_tvl {
                resolved_tvls.insert(address, usd_tvl);
            }
        }

        tvls.insert(chain_id, resolved_tvls);
    }

    Ok(warp::reply::json(&tvls))
}
