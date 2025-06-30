use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use metrom_commons::{
    api_error,
    types::amm_pool_id::AmmPoolId,
    unwrap_or_api_error,
    utoipa::{UtoipaAddress, UtoipaAmmPoolId, UtoipaU256},
    warp::ApiError,
};
use metrom_resolver_client::ResolveError;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Reply, reject::Rejection};

use crate::types::{AmmPool, AmmPoolWithTvlAndLiquidityAndId, CallContext, Token};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolsResponse {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    amm_pools: Vec<AmmPoolWithTvlAndLiquidityAndId>,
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
        .ok_or(api_error!("Unsupported chain with id {chain_id}"))?
        .pools_minimum_usd_tvl;

    let pools = unwrap_or_api_error!(
        call_context
            .resolver
            .get_amm_pools_with_usd_tvl_and_liquidity(chain_id, dex.clone())
            .await,
        "Could not resolve pools with TVL in chain with id {chain_id} for dex {dex}"
    );

    let mut procesed_pools = process_pools(pools, minimum_usd_tvl);

    procesed_pools.amm_pools.sort_by(
        |a: &AmmPoolWithTvlAndLiquidityAndId, b: &AmmPoolWithTvlAndLiquidityAndId| {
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
    amm_pool: AmmPoolWithTvlAndLiquidityAndId,
}

/// Gets valid campaign target pool by id.
///
/// Given a chain id and a pool id, resolves a valid pool on which a Metrom
/// campaign can be created. Returns 404 if the pool cannot not be resolved
/// or is not valid.
#[utoipa::path(
    get,
    path = "/amm-pools/{chainId}/{id}",
    tag = "AMM pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("id" = UtoipaAmmPoolId, Path, description = "The id of the targeted pool."),
    ),
    responses(
        (
            status = 200,
            description = "The resolved pool with TVL.",
            body = AmmPool
        ),
        (status = 404, description = "The pool could not be resolved or isn't valid.")
    )
)]
pub async fn get_amm_pool(
    call_context: Arc<CallContext>,
    chain_id: i32,
    id: AmmPoolId,
) -> Result<impl Reply, Rejection> {
    let minimum_usd_tvl = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(api_error!("Unsupported chain with id {chain_id}"))?
        .pools_minimum_usd_tvl;

    let pool = call_context
        .resolver
        .resolve_amm_pool_with_tvl_and_liquidity(chain_id, id)
        .await
        .map_err(|err| match err {
            ResolveError::Missing => warp::reject::not_found(),
            _ => warp::reject::custom(ApiError(anyhow::anyhow!(
                "Could not get pool with id {id} in chain with id {chain_id}"
            ))),
        })?;

    let mut pools = HashMap::new();
    pools.insert(id, pool);

    let mut processed_pools = process_pools(pools, minimum_usd_tvl);

    if processed_pools.amm_pools.len() != 1 {
        return Err(api_error!(
            "No pool with id {id} in chain with id {chain_id}"
        ));
    }

    Ok(warp::reply::json(&GetPoolResponse {
        resolved_tokens: processed_pools.resolved_tokens,
        amm_pool: processed_pools.amm_pools.pop().unwrap(),
    }))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetPoolLiquiditiesByAddressesQuery {
    /// The addresses for which to fetch liquidities in the target pool.
    pub addresses: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolLiquiditiesByAddressesResponse {
    liquidities: HashMap<UtoipaAddress, UtoipaU256>,
}

/// Gets liquidities by addresses on a target pool.
///
/// Given a chain id and a pool id, resolves its liquidities by addresses.
#[utoipa::path(
    get,
    path = "/amm-pools/{chainId}/{id}/liquidities-by-addresses",
    tag = "AMM pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("id" = UtoipaAmmPoolId, Path, description = "The id of the targeted pool."),
        GetPoolLiquiditiesByAddressesQuery
    ),
    responses(
        (
            status = 200,
            description = "The liquidities by addresses in the target pool.",
            body = GetPoolLiquiditiesByAddressesResponse
        ),
        (status = 404, description = "The pool could not be resolved or isn't valid.")
    )
)]
pub async fn get_amm_pool_liquidities_by_addresses(
    call_context: Arc<CallContext>,
    chain_id: i32,
    id: AmmPoolId,
    query: GetPoolLiquiditiesByAddressesQuery,
) -> Result<impl Reply, Rejection> {
    let mut addresses = HashSet::new();
    for string in query.addresses.split(",") {
        let address: Address = unwrap_or_api_error!(string.parse(), "Invalid address {string}");
        addresses.insert(address);
    }

    if addresses.is_empty() {
        return Ok(warp::reply::json(&GetPoolLiquiditiesByAddressesResponse {
            liquidities: HashMap::new(),
        }));
    }

    let liquidities_by_addresses = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_amm_pool_liquidity_by_addresses(chain_id, id, addresses)
            .await,
        "Could not resolve AMM pool liqudiity by addresses on chain with id {chain_id}"
    );

    Ok(warp::reply::json(&GetPoolLiquiditiesByAddressesResponse {
        liquidities: liquidities_by_addresses
            .into_iter()
            .map(|(address, liquidity)| (UtoipaAddress(address), UtoipaU256(liquidity.into())))
            .collect(),
    }))
}

struct ProcessedPools {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    amm_pools: Vec<AmmPoolWithTvlAndLiquidityAndId>,
}

fn process_pools(
    pools: HashMap<AmmPoolId, metrom_resolver_client::AmmPoolWithTvlAndLiquidity>,
    minimum_usd_tvl: f64,
) -> ProcessedPools {
    let mut resolved_tokens: HashMap<UtoipaAddress, Token> = HashMap::new();
    let mut amm_pools = Vec::with_capacity(pools.len());
    for (id, pool) in pools.into_iter() {
        if pool.usd_tvl < minimum_usd_tvl {
            continue;
        }

        amm_pools.push(AmmPoolWithTvlAndLiquidityAndId {
            id: id.into(),
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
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
            liquidity: pool.liquidity.into(),
        });
    }

    ProcessedPools {
        amm_pools,
        resolved_tokens,
    }
}
