use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::{
    stream::{FuturesUnordered, StreamExt},
    TryFutureExt,
};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, GetAllPoolsWithTvlsError, PostResolvePoolsError},
    resolvers::pools::PoolToken,
    types::CallContext,
    utils::convert_map_keys_to_i32,
};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolWithTvl {
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub fee: Option<f64>,
    pub usd_tvl: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveQuery {
    with_usd_tvls: Option<bool>,
}

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: ResolveQuery,
    body: HashMap<String, Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let body = convert_map_keys_to_i32(body).map_err(|err| {
        tracing::error!("Could not convert body keys to i32: {:?}", err);
        warp::reject::reject()
    })?;

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        let chain_resolvers = &call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ApiError::ResolvePools(
                PostResolvePoolsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(
            chain_resolvers
                .pools
                .resolve(addresses.into_iter().collect(), &chain_resolvers.tokens),
        );
    }

    let mut pools = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_pools) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolvePools(PostResolvePoolsError::Resolve(err)))
        })?;
        pools.insert(chain_id, resolved_pools);
    }

    if query
        .with_usd_tvls
        .map(|with_usd_tvls| !with_usd_tvls)
        .unwrap_or(true)
    {
        Ok(warp::reply::json(&pools))
    } else {
        let pool_addresses = pools.iter().fold(
            HashMap::new(),
            |mut acc: HashMap<i32, HashSet<Address>>, (chain_id, pools)| {
                acc.entry(*chain_id).or_default().extend(pools.keys());
                acc
            },
        );

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
        for (chain_id, addresses) in pool_addresses.into_iter() {
            let chain_resolvers = &call_context
                .get(&chain_id)
                .ok_or(warp::reject::custom(ApiError::ResolvePools(
                    PostResolvePoolsError::UnsupportedChain(chain_id),
                )))?
                .resolvers;

            futures.push(
                chain_resolvers
                    .tvls
                    .resolve(addresses, &chain_resolvers.prices),
            );
        }

        let mut pools_with_tvl: HashMap<i32, HashMap<Address, PoolWithTvl>> = HashMap::new();
        while let Some(result) = futures.next().await {
            let (chain_id, resolved_tvls) = result.map_err(|err| {
                warp::reject::custom(ApiError::ResolvePools(PostResolvePoolsError::ResolveTvls(
                    err,
                )))
            })?;

            let pools_in_chain = pools.remove(&chain_id).ok_or(ApiError::ResolvePools(
                PostResolvePoolsError::MissingChainId(chain_id),
            ))?;

            for (address, pool) in pools_in_chain.into_iter() {
                let usd_tvl = resolved_tvls.get(&address).copied();
                if usd_tvl.is_some() {
                    pools_with_tvl.entry(chain_id).or_default().insert(
                        address,
                        PoolWithTvl {
                            amm: pool.amm,
                            token0: pool.token0,
                            token1: pool.token1,
                            fee: pool.fee,
                            usd_tvl,
                        },
                    );
                }
            }
        }

        Ok(warp::reply::json(&pools_with_tvl))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAllWithUsdTvlsQuery {
    chain_id: i32,
    amm: String,
}

pub async fn get_all_with_usd_tvls(
    call_context: Arc<CallContext>,
    query: GetAllWithUsdTvlsQuery,
) -> Result<impl Reply, Rejection> {
    let chain_context = call_context
        .get(&query.chain_id)
        .ok_or(warp::reject::custom(ApiError::GetAllPoolsWithTvls(
            GetAllPoolsWithTvlsError::UnsupportedChain(query.chain_id),
        )))?;

    let amm_subgraph_client = chain_context
        .amm_subgraph_clients
        .iter()
        .find(|client| client.amm == query.amm.clone())
        .ok_or(warp::reject::custom(ApiError::GetAllPoolsWithTvls(
            GetAllPoolsWithTvlsError::UnsupportedAmm(query.amm),
        )))?;

    let pool_addresses = amm_subgraph_client
        .fetch_all_pool_addresses()
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetAllPoolsWithTvls(
                GetAllPoolsWithTvlsError::FetchPoolAddresses(err),
            ))
        })?;

    let ((_, resolved_pools), (_, resolved_tvls)) = futures::try_join!(
        chain_context
            .resolvers
            .pools
            .resolve(pool_addresses.clone(), &chain_context.resolvers.tokens)
            .map_err(|err| warp::reject::custom(ApiError::GetAllPoolsWithTvls(
                GetAllPoolsWithTvlsError::ResolvePools(err)
            ))),
        chain_context
            .resolvers
            .tvls
            .resolve(pool_addresses, &chain_context.resolvers.prices)
            .map_err(|err| warp::reject::custom(ApiError::GetAllPoolsWithTvls(
                GetAllPoolsWithTvlsError::ResolveTvls(err)
            )))
    )?;

    let mut resolved_pools_with_tvl: HashMap<Address, PoolWithTvl> = HashMap::new();
    for (address, resolved_pool) in resolved_pools.into_iter() {
        let usd_tvl = resolved_tvls.get(&address).copied();
        if usd_tvl.is_some() {
            resolved_pools_with_tvl.insert(
                address,
                PoolWithTvl {
                    amm: resolved_pool.amm,
                    token0: resolved_pool.token0,
                    token1: resolved_pool.token1,
                    fee: resolved_pool.fee,
                    usd_tvl,
                },
            );
        }
    }

    Ok(warp::reply::json(&resolved_pools_with_tvl))
}
