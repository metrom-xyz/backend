use std::{collections::HashMap, sync::Arc};

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::{types::amm_pool_id::AmmPoolId, unwrap_or_api_error};
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: HashMap<i32, Vec<AmmPoolId>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, ids) in body.into_iter() {
        let chain_resolvers = &unwrap_or_api_error!(
            call_context.get(&chain_id),
            "Unsupported chain with id {chain_id}"
        )
        .resolvers;

        futures.push(chain_resolvers.amms.resolve_pools(
            ids.into_iter().collect(),
            &chain_resolvers.prices,
            true,
            false,
        ));
    }

    let mut tvls: HashMap<i32, HashMap<AmmPoolId, f64>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_pools) = unwrap_or_api_error!(result, "Could not resolve pools");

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
