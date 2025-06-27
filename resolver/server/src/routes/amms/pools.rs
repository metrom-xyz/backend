use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::{types::amm_pool_id::AmmPoolId, unwrap_or_api_error};
use metrom_resolver_commons::ResolveAmmPoolsQuery;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: ResolveAmmPoolsQuery,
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
            query.with_liquidity.unwrap_or(false),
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

pub async fn get_liquidities_by_addresses(
    call_context: Arc<CallContext>,
    body: HashMap<i32, HashMap<AmmPoolId, Vec<Address>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses_by_pool_id) in body.into_iter() {
        let chain_resolvers = &unwrap_or_api_error!(
            call_context.get(&chain_id),
            "Unsupported chain with is {chain_id}"
        )
        .resolvers;

        let addresses_by_pool_id: HashMap<AmmPoolId, HashSet<Address>> = addresses_by_pool_id
            .into_iter()
            .map(|(pool_id, addresses)| {
                let deduped_addresses: HashSet<Address> = addresses.into_iter().collect();
                (pool_id, deduped_addresses)
            })
            .collect();

        futures.push(
            chain_resolvers
                .amms
                .resolve_liquidities_by_addresses(addresses_by_pool_id),
        );
    }

    let mut liquidities_by_addresses = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_liquidities_by_addresses) =
            unwrap_or_api_error!(result, "Could not resolve liquidities by addresses");
        liquidities_by_addresses.insert(chain_id, resolved_liquidities_by_addresses);
    }

    Ok(warp::reply::json(&liquidities_by_addresses))
}
