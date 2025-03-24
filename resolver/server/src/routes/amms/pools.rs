use std::{collections::HashMap, sync::Arc};

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::{types::amm_pool_id::AmmPoolId, unwrap_or_api_error};
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::types::CallContext;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveQuery {
    with_usd_tvls: Option<bool>,
}

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: ResolveQuery,
    body: HashMap<i32, Vec<AmmPoolId>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        let chain_resolvers = &unwrap_or_api_error!(
            call_context.get(&chain_id),
            "Unsupported chain with is {chain_id}"
        )
        .resolvers;

        futures.push(chain_resolvers.amms.resolve_pools(
            addresses.into_iter().collect(),
            &chain_resolvers.prices,
            query.with_usd_tvls.unwrap_or(false),
        ));
    }

    let mut pools = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_pools) = unwrap_or_api_error!(result, "Could not resolve pools");
        pools.insert(chain_id, resolved_pools);
    }

    Ok(warp::reply::json(&pools))
}

pub async fn get_all_with_usd_tvls(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.get(&chain_id),
        "Unsupported chain with is {chain_id}"
    );

    Ok(warp::reply::json(&unwrap_or_api_error!(
        chain_context
            .resolvers
            .amms
            .resolve_all_pools_with_usd_tvl(dex, &chain_context.resolvers.prices)
            .await,
        "Could not resolve all pools with USD TVL"
    )))
}
