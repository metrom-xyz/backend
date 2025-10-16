use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use metrom_commons::{
    api_error,
    types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType, serde::SerdeU256},
    unwrap_or_api_error,
};
use metrom_resolver_client::{ResolveError, Token};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Reply, reject::Rejection};

use crate::types::{call_context::CallContext, utoipa::AmmPoolWithTvlAndLiquidityAndId};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolsResponse {
    #[schema(value_type = HashMap<String, Token>)]
    /// The resolved tokens
    resolved_tokens: HashMap<Address, Token>,
    /// The AMM pools
    amm_pools: Vec<AmmPoolWithTvlAndLiquidityAndId>,
}

/// Gets valid campaign target pools.
///
/// Given a chain id and an AMM, gets all the valid pools on which a Metrom
/// campaign can be created on in that chain and on that AMM.
#[utoipa::path(
    get,
    operation_id = "get-amm-pools-v2",
    path = "/amm-pools/{chainType}/{chainId}/{dex}",
    tag = "AMM pools",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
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
    chain_type: ChainType,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let pools_minimum_usd_tvl = unwrap_or_api_error!(
        call_context.chain_context_by_type_and_id(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with type {chain_type} and id {chain_id}"
    )
    .pools_minimum_usd_tvl;

    let pools = unwrap_or_api_error!(
        call_context
            .resolver
            .get_amm_pools_with_usd_tvl_and_liquidity(chain_type, chain_id, dex.clone())
            .await,
        StatusCode::BAD_REQUEST,
        "Could not resolve pools with TVL in chain with type {chain_type} and id {chain_id} for dex {dex}"
    );

    let mut processed_pools = process_pools(pools, pools_minimum_usd_tvl);

    processed_pools.amm_pools.sort_by(
        |a: &AmmPoolWithTvlAndLiquidityAndId, b: &AmmPoolWithTvlAndLiquidityAndId| {
            b.usd_tvl.partial_cmp(&a.usd_tvl).unwrap()
        },
    );

    Ok(warp::reply::json(&GetPoolsResponse {
        resolved_tokens: processed_pools.resolved_tokens,
        amm_pools: processed_pools.amm_pools,
    }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolResponse {
    #[schema(value_type = HashMap<String, Token>)]
    /// The resolved tokens
    resolved_tokens: HashMap<Address, Token>,
    /// The AMM pools
    amm_pool: AmmPoolWithTvlAndLiquidityAndId,
}

/// Gets valid campaign target pool by id.
///
/// Given a chain id and a pool id, resolves a valid pool on which a Metrom
/// campaign can be created. Returns 404 if the pool cannot not be resolved
/// or is not valid.
#[utoipa::path(
    get,
    operation_id = "get-amm-pool-v2",
    path = "/amm-pools/{chainType}/{chainId}/{id}",
    tag = "AMM pools",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("id" = AmmPoolId, Path, description = "The id of the targeted pool."),
    ),
    responses(
        (
            status = 200,
            description = "The resolved pool with TVL.",
            body = GetPoolResponse
        ),
        (status = 404, description = "The pool could not be resolved or isn't valid.")
    )
)]
pub async fn get_amm_pool(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    id: AmmPoolId,
) -> Result<impl Reply, Rejection> {
    let pools_minimum_usd_tvl = unwrap_or_api_error!(
        call_context.chain_context_by_type_and_id(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with type {chain_type} and id {chain_id}"
    )
    .pools_minimum_usd_tvl;

    let pool = match call_context
        .resolver
        .resolve_amm_pool_with_tvl_and_liquidity(chain_type, chain_id, id)
        .await
    {
        Ok(pool) => pool,
        Err(err) => match err {
            ResolveError::Missing => api_error!(
                StatusCode::NOT_FOUND,
                "No pool with id {id} in chain with type {chain_type} and id {chain_id}"
            ),
            _ => api_error!(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not get pool with id {id} in chain with type {chain_type} and id {chain_id}"
            ),
        },
    };

    let mut pools = HashMap::new();
    pools.insert(id, pool);

    let mut processed_pools = process_pools(pools, pools_minimum_usd_tvl);

    if processed_pools.amm_pools.len() != 1 {
        api_error!(
            StatusCode::NOT_FOUND,
            "No pool with id {id} in chain with type {chain_type} and id {chain_id}"
        );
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
    #[schema(value_type = HashMap<String, String>)]
    /// The resolved liquidities
    liquidities: HashMap<Address, SerdeU256>,
}

/// Gets liquidities by addresses on a target pool.
///
/// Given a chain id and a pool id, resolves its liquidities by addresses.
#[utoipa::path(
    get,
    operation_id = "get-amm-pool-liquidities-by-addresses-v2",
    path = "/amm-pools/{chainType}/{chainId}/{id}/liquidities-by-addresses",
    tag = "AMM pools",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("id" = AmmPoolId, Path, description = "The id of the targeted pool."),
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
    chain_type: ChainType,
    chain_id: i32,
    id: AmmPoolId,
    query: GetPoolLiquiditiesByAddressesQuery,
) -> Result<impl Reply, Rejection> {
    let mut addresses = HashSet::new();
    for string in query.addresses.split(",") {
        let address: Address = unwrap_or_api_error!(
            string.parse(),
            StatusCode::BAD_REQUEST,
            "Invalid address {string}"
        );
        addresses.insert(address);
    }

    if addresses.is_empty() {
        return Ok(warp::reply::json(&GetPoolLiquiditiesByAddressesResponse {
            liquidities: HashMap::new(),
        }));
    }

    let raw_liquidities = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_amm_pool_liquidity_by_addresses(chain_type, chain_id, id, addresses)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve AMM pool liqudiity by addresses on chain with type {chain_type} and id {chain_id}"
    );

    Ok(warp::reply::json(&GetPoolLiquiditiesByAddressesResponse {
        liquidities: raw_liquidities
            .into_iter()
            .map(|(address, liquidity)| (address, liquidity.into()))
            .collect(),
    }))
}

struct ProcessedPools {
    resolved_tokens: HashMap<Address, Token>,
    amm_pools: Vec<AmmPoolWithTvlAndLiquidityAndId>,
}

fn process_pools(
    pools: HashMap<AmmPoolId, metrom_resolver_client::AmmPoolWithTvlAndLiquidity>,
    minimum_usd_tvl: f64,
) -> ProcessedPools {
    let mut resolved_tokens: HashMap<Address, Token> = HashMap::new();
    let mut amm_pools = Vec::with_capacity(pools.len());
    for (id, pool) in pools.into_iter() {
        if pool.usd_tvl < minimum_usd_tvl {
            continue;
        }

        amm_pools.push(AmmPoolWithTvlAndLiquidityAndId {
            id,
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| {
                    resolved_tokens.insert(
                        token.address,
                        Token {
                            decimals: token.decimals,
                            symbol: token.symbol,
                            name: token.name,
                        },
                    );
                    token.address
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
