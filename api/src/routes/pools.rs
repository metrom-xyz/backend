use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_client::PoolToken;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    error::{ApiError, GetPoolsError},
    types::CallContext,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub chain_id: i32,
    pub amm: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolWithAddress {
    pub address: Address,
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub fee: Option<f64>,
    pub usd_tvl: Option<f64>,
}

// FIXME: consider moving at least part of this to the
// resolver server, as right now we make potentially 3 calls
// on all pools to resolve everything:
// 1. (here) get all pool addresses
// 2. (in the resolver server) resolve all pools
// 3. (in the resolver server) resolve pool tvl
pub async fn get_pools(
    call_context: Arc<CallContext>,
    minimum_usd_tvl: f64,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let mut futures = call_context
        .amm_subgraph_clients
        .iter()
        .filter(|client| query.chain_id == client.chain_id)
        .map(|subgraph| subgraph.fetch_all_pool_addresses())
        .collect::<FuturesUnordered<_>>();

    let mut addresses = HashSet::new();
    while let Some(result) = futures.next().await {
        addresses.extend(
            result
                .map_err(|err| {
                    warp::reject::custom(ApiError::GetPools(
                        query.chain_id,
                        query.amm.clone(),
                        GetPoolsError::FetchAddresses(err),
                    ))
                })?
                .into_iter(),
        );
    }

    let mut addresses_by_chain_id = HashMap::new();
    addresses_by_chain_id.insert(query.chain_id, addresses);

    let resolved_pools = call_context
        .resolver
        .resolve_pools(addresses_by_chain_id, true)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetPools(
                query.chain_id,
                query.amm.clone(),
                GetPoolsError::Resolve(err),
            ))
        })?
        .remove(&query.chain_id)
        .ok_or(warp::reject::custom(ApiError::GetPools(
            query.chain_id,
            query.amm.clone(),
            GetPoolsError::MissingResolvedPools,
        )))?;

    let mut pools = vec![];
    for (address, resolved_pool) in resolved_pools.into_iter() {
        if resolved_pool
            .usd_tvl
            .map(|tvl| tvl < minimum_usd_tvl)
            .unwrap_or(true)
        {
            continue;
        }

        pools.push(PoolWithAddress {
            address,
            amm: resolved_pool.amm,
            token0: resolved_pool.token0,
            token1: resolved_pool.token1,
            fee: resolved_pool.fee,
            usd_tvl: resolved_pool.usd_tvl,
        })
    }

    Ok(warp::reply::json(&pools))
}
