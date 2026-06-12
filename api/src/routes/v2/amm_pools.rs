use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use metrom_commons::{
    http::ApiError,
    types::{
        address::Address, amm_pool_id::AmmPoolId,
        chain_scoped_address::ChainScopedAddress, chain_type::ChainType, serde::SerdeU256,
    },
};
use metrom_resolver_client::{ResolveError, Token};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::types::{call_context::CallContext, utoipa::AmmPoolWithTvlAndLiquidityAndId};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolsResponse {
    #[schema(value_type = HashMap<String, Token>)]
    /// The resolved tokens
    tokens: HashMap<ChainScopedAddress, Token>,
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
    path = "/amms/{chainType}/{chainId}/{dex}/pools",
    tag = "AMMs",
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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, dex)): Path<(ChainType, i32, String)>,
) -> Result<Json<GetPoolsResponse>, ApiError> {
    let pools_minimum_usd_tvl = call_context
        .chain_context_by_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?
        .pools_minimum_usd_tvl;

    let pools = call_context
        .resolver
        .get_amm_pools_with_usd_tvl_and_liquidity(chain_type, chain_id, dex.clone())
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Could not resolve pools with TVL in chain with type {chain_type} and id {chain_id} for dex {dex}"
            ),
            cause: Some(cause.into()),
        })?;

    let mut processed_pools = process_pools(chain_type, pools, pools_minimum_usd_tvl);

    processed_pools.amm_pools.sort_by(
        |a: &AmmPoolWithTvlAndLiquidityAndId, b: &AmmPoolWithTvlAndLiquidityAndId| {
            b.usd_tvl.partial_cmp(&a.usd_tvl).unwrap()
        },
    );

    Ok(Json(GetPoolsResponse {
        tokens: processed_pools.tokens,
        amm_pools: processed_pools.amm_pools,
    }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolResponse {
    #[schema(value_type = HashMap<String, Token>)]
    /// The resolved tokens
    tokens: HashMap<ChainScopedAddress, Token>,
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
    path = "/amms/{chainType}/{chainId}/pools/{id}",
    tag = "AMMs",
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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, id)): Path<(ChainType, i32, AmmPoolId)>,
) -> Result<Json<GetPoolResponse>, ApiError> {
    let pools_minimum_usd_tvl = call_context
        .chain_context_by_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?
        .pools_minimum_usd_tvl;

    let pool = match call_context
        .resolver
        .resolve_amm_pool_with_tvl_and_liquidity(chain_type, chain_id, id)
        .await
    {
        Ok(pool) => pool,
        Err(ResolveError::Missing) => {
            return Err(ApiError {
                status: StatusCode::NOT_FOUND,
                message: format!(
                    "No pool with id {id} in chain with type {chain_type} and id {chain_id}"
                ),
                cause: None,
            });
        }
        Err(_) => {
            return Err(ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not get pool with id {id} in chain with type {chain_type} and id {chain_id}"
                ),
                cause: None,
            });
        }
    };

    let mut pools = HashMap::new();
    pools.insert(id, pool);

    let mut processed_pools = process_pools(chain_type, pools, pools_minimum_usd_tvl);

    if processed_pools.amm_pools.len() != 1 {
        return Err(ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!(
                "Pool with id {id} in chain with type {chain_type} and id {chain_id} is not eligible: a minimum liquidity of {pools_minimum_usd_tvl} USD is required"
            ),
            cause: None,
        });
    }

    Ok(Json(GetPoolResponse {
        tokens: processed_pools.tokens,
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
    liquidities: HashMap<ChainScopedAddress, SerdeU256>,
}

/// Gets liquidities by addresses on a target pool.
///
/// Given a chain id and a pool id, resolves its liquidities by addresses.
#[utoipa::path(
    get,
    operation_id = "get-amm-pool-liquidities-by-addresses-v2",
    path = "/amms/{chainType}/{chainId}/pools/{id}/liquidities-by-addresses",
    tag = "AMMs",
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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, id)): Path<(ChainType, i32, AmmPoolId)>,
    AxumQuery(query): AxumQuery<GetPoolLiquiditiesByAddressesQuery>,
) -> Result<Json<GetPoolLiquiditiesByAddressesResponse>, ApiError> {
    let mut addresses = HashSet::new();
    for string in query.addresses.split(",") {
        let address: Address = string.parse().map_err(|cause: <Address as std::str::FromStr>::Err| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Invalid address {string}"),
            cause: Some(cause.into()),
        })?;
        addresses.insert(address);
    }

    if addresses.is_empty() {
        return Ok(Json(GetPoolLiquiditiesByAddressesResponse {
            liquidities: HashMap::new(),
        }));
    }

    let raw_liquidities = call_context
        .resolver
        .resolve_amm_pool_liquidity_by_addresses(chain_type, chain_id, id, addresses)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve AMM pool liqudiity by addresses on chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(GetPoolLiquiditiesByAddressesResponse {
        liquidities: raw_liquidities
            .into_iter()
            .map(|(address, liquidity)| {
                (ChainScopedAddress::new(chain_type, address), liquidity.into())
            })
            .collect(),
    }))
}

struct ProcessedPools {
    tokens: HashMap<ChainScopedAddress, Token>,
    amm_pools: Vec<AmmPoolWithTvlAndLiquidityAndId>,
}

fn process_pools(
    chain_type: ChainType,
    pools: HashMap<AmmPoolId, metrom_resolver_client::AmmPoolWithTvlAndLiquidity>,
    minimum_usd_tvl: f64,
) -> ProcessedPools {
    let mut tokens: HashMap<ChainScopedAddress, Token> = HashMap::new();
    let mut amm_pools = Vec::with_capacity(pools.len());
    for (id, pool) in pools.into_iter() {
        if pool.usd_tvl < minimum_usd_tvl {
            continue;
        }

        amm_pools.push(AmmPoolWithTvlAndLiquidityAndId {
            id: ChainScopedAddress::new(chain_type, id),
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| {
                    let scoped = ChainScopedAddress::new(chain_type, token.address);
                    tokens.insert(
                        scoped,
                        Token {
                            decimals: token.decimals,
                            symbol: token.symbol,
                            name: token.name,
                        },
                    );
                    scoped
                })
                .collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
            liquidity: pool.liquidity.into(),
        });
    }

    ProcessedPools { amm_pools, tokens }
}
