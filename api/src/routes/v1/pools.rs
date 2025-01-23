use std::sync::Arc;

use alloy::primitives::Address;
use metrom_resolver_client::ResolveError;
use warp::{Rejection, Reply};

use crate::{
    routes::v1::error::ApiError,
    types::{CallContext, PoolWithTvl, PoolWithTvlAndAddress, UtoipaAddress},
};

use super::error::{GetPoolError, GetPoolsError};

/// Gets valid campaign target pools.
///
/// Given a chain id and an AMM, gets all the valid pools on which a Metrom
/// campaign can be created on in that chain and on that AMM.
#[utoipa::path(
    get,
    path = "/pools/{chainId}/{dex}",
    tag = "Pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("dex" = String, Path, description = "The id of the targeted dex.")
    ),
    responses(
        (status = 200, description = "A full list of pools on which a Metrom campaign can be created in the targeted chain for the targeted AMM.", body = Vec<PoolWithTvlAndAddress>)
    )
)]
pub async fn get_pools(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let minimum_usd_tvl = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(warp::reject::custom(ApiError::GetPools(
            chain_id,
            dex.clone(),
            GetPoolsError::UnsupportedChain,
        )))?
        .pools_minimum_usd_tvl;

    let pools = call_context
        .resolver
        .get_pools_with_usd_tvl(chain_id, dex.clone())
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetPools(
                chain_id,
                dex,
                GetPoolsError::Resolve(err),
            ))
        })?;

    let mut valid_pools: Vec<PoolWithTvlAndAddress> = vec![];
    for resolved_pool_with_address in pools.into_iter() {
        if resolved_pool_with_address.1.usd_tvl >= minimum_usd_tvl {
            valid_pools.push(resolved_pool_with_address.into())
        }
    }

    valid_pools.sort_by(|a, b| b.usd_tvl.partial_cmp(&a.usd_tvl).unwrap());

    Ok(warp::reply::json(&valid_pools))
}

/// Gets valid campaign target pool by address.
///
/// Given a chain id and an address, resolves it to a valid pool on which a Metrom
/// campaign can be created. Returns 404 if the pool cannot not be resolved.
#[utoipa::path(
    get,
    path = "/pools/{chainId}/{address}",
    tag = "Pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("address" = UtoipaAddress, Path, description = "The address of the targeted pool."),
    ),
    responses(
        (
            status = 200,
            description = "The resolved pool with TVL.",
            body = PoolWithTvl
        )
    )
)]
pub async fn get_pool(
    call_context: Arc<CallContext>,
    chain_id: i32,
    address: Address,
) -> Result<impl Reply, Rejection> {
    let minimum_usd_tvl = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(warp::reject::custom(ApiError::GetPool(
            chain_id,
            address,
            GetPoolError::UnsupportedChain,
        )))?
        .pools_minimum_usd_tvl;

    let pool = call_context
        .resolver
        .resolve_pool_with_tvl(chain_id, address)
        .await
        .map_err(|err| match err {
            ResolveError::Missing => warp::reject::not_found(),
            err => warp::reject::custom(ApiError::GetPool(
                chain_id,
                address,
                GetPoolError::Resolve(err),
            )),
        })?;

    if pool.usd_tvl < minimum_usd_tvl {
        Err(warp::reject::not_found())
    } else {
        Ok(warp::reply::json(&pool))
    }
}
