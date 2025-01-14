use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_commons::{convert_map_keys_to_i32, AmmPoolWithTvl};
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, GetAllPoolsWithTvlsError, PostResolveAmmPoolsError},
    types::CallContext,
};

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
            .ok_or(warp::reject::custom(ApiError::ResolveAmmPools(
                PostResolveAmmPoolsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(
            chain_resolvers
                .amms
                .pools
                .resolve(addresses.into_iter().collect(), &chain_resolvers.tokens),
        );
    }

    let mut pools = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_pools) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolveAmmPools(
                PostResolveAmmPoolsError::Resolve(err),
            ))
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
                .ok_or(warp::reject::custom(ApiError::ResolveAmmPools(
                    PostResolveAmmPoolsError::UnsupportedChain(chain_id),
                )))?
                .resolvers;

            futures.push(
                chain_resolvers
                    .amms
                    .tvls
                    .resolve(addresses, &chain_resolvers.prices),
            );
        }

        let mut pools_with_tvl: HashMap<i32, HashMap<Address, AmmPoolWithTvl>> = HashMap::new();
        while let Some(result) = futures.next().await {
            let (chain_id, resolved_tvls) = result.map_err(|err| {
                warp::reject::custom(ApiError::ResolveAmmPools(
                    PostResolveAmmPoolsError::ResolveTvls(err),
                ))
            })?;

            let pools_in_chain = pools.remove(&chain_id).ok_or(ApiError::ResolveAmmPools(
                PostResolveAmmPoolsError::MissingChainId(chain_id),
            ))?;

            for (address, pool) in pools_in_chain.into_iter() {
                let usd_tvl = resolved_tvls.get(&address).copied();
                if usd_tvl.is_some() {
                    pools_with_tvl.entry(chain_id).or_default().insert(
                        address,
                        AmmPoolWithTvl {
                            dex: pool.dex,
                            amm: pool.amm,
                            tokens: pool.tokens,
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

pub async fn get_all_with_usd_tvls(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let chain_context =
        call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ApiError::GetAllPoolsWithTvls(
                GetAllPoolsWithTvlsError::UnsupportedChain(chain_id),
            )))?;

    Ok(warp::reply::json(
        &chain_context
            .resolvers
            .amms
            .pools
            .resolve_all_with_usd_tvl(dex, &chain_context.resolvers.prices)
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetAllPoolsWithTvls(
                    GetAllPoolsWithTvlsError::Resolve(err),
                ))
            })?,
    ))
}
