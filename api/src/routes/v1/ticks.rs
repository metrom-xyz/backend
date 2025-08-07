use std::sync::Arc;

use metrom_commons::types::{amm_pool_id::AmmPoolId, chain_type::ChainType};
use warp::{Rejection, Reply};

use crate::{routes::v2, types::CallContext};

/// Gets initialized ticks in range for a pool.
///
/// Given a chain id, a concentrated liquidity pool id and an amount of
/// surrounding ticks to fetch (starting from the currently active tick), gets
/// all the initialized ticks in the range plus data regarding the current tick.
/// This data can be used to render a liquidity density chart.
#[utoipa::path(
    get,
    operation_id = "get-initialized-ticks-v1",
    path = "/initialized-ticks/{chainId}/{poolId}",
    tag = "Ticks",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("poolId" = AmmPoolId, Path, description = "The id of the targeted pool. This must be a concentrated liquidity pool."),
        v2::ticks::InitializedTicksQuery
    ),
    responses(
        (
            status = 200,
            description = "A list of initialized ticks in the range [currentTickIdx - surroundingTicksAmount, currentTickIdx + surroundingTicksAmount] and data regarding the currently active tick of the pool on the target chain.",
            body = v2::ticks::InitializedTicksResponse
        )
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_initialized_ticks(
    call_context: Arc<CallContext>,
    chain_id: i32,
    pool_id: AmmPoolId,
    query: v2::ticks::InitializedTicksQuery,
) -> Result<impl Reply, Rejection> {
    v2::ticks::get_initialized_ticks(call_context, ChainType::Evm, chain_id, pool_id, query).await
}

/// Gets current and liquidity in a range for a pool.
///
/// Given a chain id, a tick range and a pool id for a concentrated liquidity pool,
/// fetches its currently active liquidity and the liquidity in the given range.
#[utoipa::path(
    get,
    operation_id = "get-liquidities-in-range-v1",
    path = "/liquidities-in-range/{chainId}/{poolId}",
    tag = "Ticks",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("poolId" = AmmPoolId, Path, description = "The id of the targeted pool. This must be a concentrated liquidity pool."),
        v2::ticks::LiquidityInRangeQuery
    ),
    responses(
        (
            status = 200,
            description = "The currently active liquidity in the pool and the liquidity in the requested range",
            body = v2::ticks::LiquidityInRangeResponse
        )
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_liquidity_in_range(
    call_context: Arc<CallContext>,
    chain_id: i32,
    pool_id: AmmPoolId,
    query: v2::ticks::LiquidityInRangeQuery,
) -> Result<impl Reply, Rejection> {
    v2::ticks::get_liquidity_in_range(call_context, ChainType::Evm, chain_id, pool_id, query).await
}
