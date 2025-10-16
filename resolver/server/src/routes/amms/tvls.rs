use std::{collections::HashMap, sync::Arc};

use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, amm_pool_id::AmmPoolId},
    unwrap_or_api_error,
};
use reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<Vec<AmmPoolId>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, ids) in chains.into_iter() {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            futures.push(
                chain_resolvers
                    .amm
                    .resolve_pools(
                        ids.into_iter().collect(),
                        &call_context.coingecko_resolver,
                        &chain_resolvers.prices,
                        true,
                        false,
                    )
                    .map_ok(move |tvls| (chain_type, chain_id, tvls)),
            );
        }
    }

    let mut tvls: ByChainTypeAndId<HashMap<AmmPoolId, f64>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_pools) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve pools"
        );

        let mut resolved_tvls = HashMap::new();
        for (address, pool) in resolved_pools.into_iter() {
            if let Some(usd_tvl) = pool.usd_tvl {
                resolved_tvls.insert(address, usd_tvl);
            }
        }

        tvls.entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_tvls.into_iter());
    }

    Ok(warp::reply::json(&tvls))
}
