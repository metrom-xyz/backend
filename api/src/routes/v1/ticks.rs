use std::sync::Arc;

use alloy::primitives::Address;
use metrom_commons::subgraphs::SerdeU256;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    routes::v1::error::{ApiError, GetLiquidityDensityBreakdownsError},
    types::{CallContext, UtoipaAddress, UtoipaI256, UtoipaU256},
};

use super::error::GetLiquidityInRangeError;

const MAX_SURROUNDING_TICKS_AMOUNT: i32 = 300;
const MAX_RANGE_TICKS_AMOUNT: i32 = 4000;

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct InitializedTicksQuery {
    /// The amount of ticks to fetch surrounding the central "current" tick on both sides.
    pub surrounding_ticks_amount: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tick {
    pub idx: i32,
    pub liquidity_net: UtoipaI256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTick {
    pub idx: i32,
    pub liquidity: UtoipaU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitializedTicksResponse {
    pub active_tick: ActiveTick,
    pub ticks: Vec<Tick>,
}

/// Gets initialized ticks in range for a pool.
///
/// Given a chain id, a concentrated liquidity pool address and an amount of
/// surrounding ticks to fetch (starting from the currently active tick), gets
/// all the initialized ticks in the range plus data regarding the current tick.
/// This data can be used to render a liquidity density chart.
#[utoipa::path(
    get,
    path = "/initialized-ticks/{chainId}/{poolAddress}",
    tag = "Ticks",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("poolAddress" = UtoipaAddress, Path, description = "The address of the targeted pool. This must be a concentrated liquidity pool."),
        InitializedTicksQuery
    ),
    responses(
        (
            status = 200,
            description = "A list of initialized ticks in the range [currentTickIdx - surroundingTicksAmount, currentTickIdx + surroundingTicksAmount] and data regarding the currently active tick of the pool on the target chain.",
            body = InitializedTicksResponse
        )
    )
)]
pub async fn get_initialized_ticks(
    call_context: Arc<CallContext>,
    chain_id: i32,
    pool_address: Address,
    query: InitializedTicksQuery,
) -> Result<impl Reply, Rejection> {
    if query.surrounding_ticks_amount < 0
        || query.surrounding_ticks_amount > MAX_SURROUNDING_TICKS_AMOUNT
    {
        return Err(warp::reject::custom(
            ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                pool_address,
                GetLiquidityDensityBreakdownsError::InvalidSurroundingTicksAmount(
                    query.surrounding_ticks_amount,
                ),
            ),
        ));
    }

    let pool = call_context
        .resolver
        .resolve_amm_pool_without_tvl(chain_id, pool_address)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                pool_address,
                GetLiquidityDensityBreakdownsError::ResolvePool(err),
            ))
        })?;

    let subgraph_client = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(warp::reject::custom(
            ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                pool_address,
                GetLiquidityDensityBreakdownsError::UnsupportedChain,
            ),
        ))?
        .concentrated_liquidity_amm_subgraph_clients
        .get(&pool.dex)
        .ok_or(warp::reject::custom(
            ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                pool_address,
                GetLiquidityDensityBreakdownsError::GetSubgraphClient,
            ),
        ))?;

    let active_tick = subgraph_client
        .fetch_pool_active_tick(pool_address)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                pool_address,
                GetLiquidityDensityBreakdownsError::FetchCurrentTick(err),
            ))
        })?;

    let initialized_ticks_in_range = subgraph_client
        .fetch_pool_ticks_in_range(
            pool_address,
            active_tick.idx - query.surrounding_ticks_amount,
            active_tick.idx + query.surrounding_ticks_amount,
        )
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                pool_address,
                GetLiquidityDensityBreakdownsError::GetSurroundingTicks(err),
            ))
        })?;

    let mut ticks = Vec::with_capacity(initialized_ticks_in_range.len());
    for initialized_tick_in_range in initialized_ticks_in_range.into_iter() {
        ticks.push(Tick {
            idx: initialized_tick_in_range.idx.0.try_into().map_err(|err| {
                warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                    chain_id,
                    pool_address,
                    GetLiquidityDensityBreakdownsError::ConvertTickIdx(
                        initialized_tick_in_range.idx.0,
                        err,
                    ),
                ))
            })?,
            liquidity_net: initialized_tick_in_range.liquidity_net.0.into(),
        });
    }

    Ok(warp::reply::json(&InitializedTicksResponse {
        active_tick: ActiveTick {
            idx: active_tick.idx,
            liquidity: active_tick.liquidity.into(),
        },
        ticks,
    }))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct LiquidityInRangeQuery {
    /// The from tick indentifying the range.
    pub from: i32,
    /// The to tick indentifying the range.
    pub to: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquidityInRangeResponse {
    pub active_tick: ActiveTick,
    pub liquidity: UtoipaU256,
}

/// Gets current and liquidity in a range for a pool.
///
/// Given a chain id, a tick range and a pool address for a concentrated liquidity pool,
/// fetches its currently active liquidity and the liquidity in the given range.
#[utoipa::path(
    get,
    path = "/liquidities-in-range/{chainId}/{poolAddress}",
    tag = "Ticks",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("poolAddress" = UtoipaAddress, Path, description = "The address of the targeted pool. This must be a concentrated liquidity pool."),
        LiquidityInRangeQuery
    ),
    responses(
        (
            status = 200,
            description = "The currently active liquidity in the pool and the liquidity in the requested range",
            body = LiquidityInRangeResponse
        )
    )
)]
pub async fn get_liquidity_in_range(
    call_context: Arc<CallContext>,
    chain_id: i32,
    pool_address: Address,
    query: LiquidityInRangeQuery,
) -> Result<impl Reply, Rejection> {
    let range = query.to - query.from;
    if range <= 0 || range > MAX_RANGE_TICKS_AMOUNT {
        return Err(warp::reject::custom(ApiError::GetLiquidityInRange(
            chain_id,
            pool_address,
            query.from,
            query.to,
            GetLiquidityInRangeError::InvalidRange(range, MAX_RANGE_TICKS_AMOUNT),
        )));
    }

    let pool = call_context
        .resolver
        .resolve_amm_pool_without_tvl(chain_id, pool_address)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityInRange(
                chain_id,
                pool_address,
                query.from,
                query.to,
                GetLiquidityInRangeError::ResolvePool(err),
            ))
        })?;

    let subgraph_client = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(warp::reject::custom(ApiError::GetLiquidityInRange(
            chain_id,
            pool_address,
            query.from,
            query.to,
            GetLiquidityInRangeError::UnsupportedChain,
        )))?
        .concentrated_liquidity_amm_subgraph_clients
        .get(&pool.dex)
        .ok_or(warp::reject::custom(ApiError::GetLiquidityInRange(
            chain_id,
            pool_address,
            query.from,
            query.to,
            GetLiquidityInRangeError::GetSubgraphClient,
        )))?;

    let (_, _, _, (active_tick, liquidity_in_range)) = subgraph_client
        .fetch_active_tick_and_liquidity_in_range(pool_address, query.from, query.to)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityInRange(
                chain_id,
                pool_address,
                query.from,
                query.to,
                GetLiquidityInRangeError::Fetch(err),
            ))
        })?;

    Ok(warp::reply::json(&LiquidityInRangeResponse {
        active_tick: ActiveTick {
            idx: active_tick.idx,
            liquidity: UtoipaU256(SerdeU256(active_tick.liquidity)),
        },
        liquidity: UtoipaU256(SerdeU256(liquidity_in_range.liquidity)),
    }))
}
