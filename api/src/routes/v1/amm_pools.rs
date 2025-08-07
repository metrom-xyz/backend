use std::sync::Arc;

use metrom_commons::types::{amm_pool_id::AmmPoolId, chain_type::ChainType};
use warp::{Reply, reject::Rejection};

use crate::{routes::v2, types::CallContext};

/// Gets valid campaign target pools.
///
/// Given a chain id and an AMM, gets all the valid pools on which a Metrom
/// campaign can be created on in that chain and on that AMM.
#[utoipa::path(
    get,
    operation_id = "get-amm-pools-v1",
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
            body = v2::amm_pools::GetPoolsResponse
        )
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_amm_pools(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    v2::amm_pools::get_amm_pools(call_context, ChainType::Evm, chain_id, dex).await
}

/// Gets valid campaign target pool by id.
///
/// Given a chain id and a pool id, resolves a valid pool on which a Metrom
/// campaign can be created. Returns 404 if the pool cannot not be resolved
/// or is not valid.
#[utoipa::path(
    get,
    operation_id = "get-amm-pool-v1",
    path = "/amm-pools/{chainId}/{id}",
    tag = "AMM pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("id" = AmmPoolId, Path, description = "The id of the targeted pool."),
    ),
    responses(
        (
            status = 200,
            description = "The resolved pool with TVL.",
            body = v2::amm_pools::GetPoolResponse
        ),
        (status = 404, description = "The pool could not be resolved or isn't valid.")
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_amm_pool(
    call_context: Arc<CallContext>,
    chain_id: i32,
    id: AmmPoolId,
) -> Result<impl Reply, Rejection> {
    v2::amm_pools::get_amm_pool(call_context, ChainType::Evm, chain_id, id).await
}

/// Gets liquidities by addresses on a target pool.
///
/// Given a chain id and a pool id, resolves its liquidities by addresses.
#[utoipa::path(
    get,
    operation_id = "get-amm-pool-liquidities-by-addresses-v1",
    path = "/amm-pools/{chainId}/{id}/liquidities-by-addresses",
    tag = "AMM pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("id" = AmmPoolId, Path, description = "The id of the targeted pool."),
        v2::amm_pools::GetPoolLiquiditiesByAddressesQuery
    ),
    responses(
        (
            status = 200,
            description = "The liquidities by addresses in the target pool.",
            body = v2::amm_pools::GetPoolLiquiditiesByAddressesResponse
        ),
        (status = 404, description = "The pool could not be resolved or isn't valid.")
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_amm_pool_liquidities_by_addresses(
    call_context: Arc<CallContext>,
    chain_id: i32,
    id: AmmPoolId,
    query: v2::amm_pools::GetPoolLiquiditiesByAddressesQuery,
) -> Result<impl Reply, Rejection> {
    v2::amm_pools::get_amm_pool_liquidities_by_addresses(
        call_context,
        ChainType::Evm,
        chain_id,
        id,
        query,
    )
    .await
}
