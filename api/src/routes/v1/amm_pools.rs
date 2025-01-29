use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use metrom_resolver_client::ResolveError;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::{
    routes::v1::error::ApiError,
    types::{AmmPoolWithTvl, AmmPoolWithTvlAndAddress, CallContext, Token, UtoipaAddress},
};

use super::error::{GetPoolError, GetPoolsError};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolsResponse {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    amm_pools: Vec<AmmPoolWithTvlAndAddress>,
}

/// Gets valid campaign target pools.
///
/// Given a chain id and an AMM, gets all the valid pools on which a Metrom
/// campaign can be created on in that chain and on that AMM.
#[utoipa::path(
    get,
    path = "/amm-pools/{chainId}/{dex}",
    tag = "AMM pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("dex" = String, Path, description = "The id of the targeted dex.")
    ),
    responses(
        (
            status = 200,
            description = "A full list of AMM pools on which a Metrom campaign can be created in the targeted chain for the targeted AMM.",
            body = GetPoolsResponse
        )
    )
)]
pub async fn get_amm_pools(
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
        .get_amm_pools_with_usd_tvl(chain_id, dex.clone())
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetPools(
                chain_id,
                dex,
                GetPoolsError::Resolve(err),
            ))
        })?;

    let mut procesed_pools = process_pools(pools, minimum_usd_tvl);

    procesed_pools.amm_pools.sort_by(
        |a: &AmmPoolWithTvlAndAddress, b: &AmmPoolWithTvlAndAddress| {
            b.usd_tvl.partial_cmp(&a.usd_tvl).unwrap()
        },
    );

    Ok(warp::reply::json(&GetPoolsResponse {
        resolved_tokens: procesed_pools.resolved_tokens,
        amm_pools: procesed_pools.amm_pools,
    }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolResponse {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    amm_pool: AmmPoolWithTvlAndAddress,
}

/// Gets valid campaign target pool by address.
///
/// Given a chain id and an address, resolves a valid pool on which a Metrom
/// campaign can be created. Returns 404 if the pool cannot not be resolved
/// or is not valid.
#[utoipa::path(
    get,
    path = "/amm-pools/{chainId}/{address}",
    tag = "AMM pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("address" = UtoipaAddress, Path, description = "The address of the targeted pool."),
    ),
    responses(
        (
            status = 200,
            description = "The resolved pool with TVL.",
            body = AmmPoolWithTvl
        ),
        (status = 404, description = "The pool could not be resolved or wasn't valid.")
    )
)]
pub async fn get_amm_pool(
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
        .resolve_amm_pool_with_tvl(chain_id, address)
        .await
        .map_err(|err| match err {
            ResolveError::Missing => warp::reject::not_found(),
            err => warp::reject::custom(ApiError::GetPool(
                chain_id,
                address,
                GetPoolError::Resolve(err),
            )),
        })?;

    let mut pools = HashMap::new();
    pools.insert(address, pool);

    let mut processed_pools = process_pools(pools, minimum_usd_tvl);

    if processed_pools.amm_pools.len() != 1 {
        return Err(warp::reject::custom(ApiError::GetPool(
            chain_id,
            address,
            GetPoolError::NoPool,
        )));
    }

    Ok(warp::reply::json(&GetPoolResponse {
        resolved_tokens: processed_pools.resolved_tokens,
        amm_pool: processed_pools.amm_pools.pop().unwrap(),
    }))
}

struct ProcessedPools {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    amm_pools: Vec<AmmPoolWithTvlAndAddress>,
}

fn process_pools(
    pools: HashMap<Address, metrom_resolver_client::AmmPoolWithTvl>,
    minimum_usd_tvl: f64,
) -> ProcessedPools {
    let mut resolved_tokens: HashMap<UtoipaAddress, Token> = HashMap::new();
    let mut amm_pools = Vec::with_capacity(pools.len());
    for (address, pool) in pools.into_iter() {
        if pool.usd_tvl < minimum_usd_tvl {
            continue;
        }

        amm_pools.push(AmmPoolWithTvlAndAddress {
            address: address.into(),
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| {
                    resolved_tokens.insert(
                        token.address.into(),
                        Token {
                            decimals: token.decimals,
                            symbol: token.symbol.clone(),
                            name: token.name,
                        },
                    );
                    token.address.into()
                })
                .collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
        });
    }

    ProcessedPools {
        amm_pools,
        resolved_tokens,
    }
}
