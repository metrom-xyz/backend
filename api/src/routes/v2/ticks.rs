use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use metrom_commons::{
    http::ApiError,
    types::{
        amm_pool_id::AmmPoolId,
        chain_type::ChainType,
        serde::{SerdeI256, SerdeU256},
    },
};
use metrom_resolver_client::ActiveTickAndLiquidityInRange;
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    constants::{MAX_RANGE_TICKS_AMOUNT, MAX_SURROUNDING_TICKS_AMOUNT},
    types::call_context::CallContext,
};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct InitializedTicksQuery {
    /// The amount of ticks to fetch surrounding the central "current" tick on both sides.
    pub surrounding_ticks_amount: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTick {
    /// The tick index
    pub idx: i32,
    #[schema(value_type = String, example = "100000")]
    /// The active liquidity
    pub liquidity: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tick {
    /// The tick index
    pub idx: i32,
    #[schema(value_type = String, example = "-100000")]
    /// The liquidity net for the tick
    pub liquidity_net: SerdeI256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitializedTicksResponse {
    /// The active tick
    pub active_tick: ActiveTick,
    /// The initialized ticks in range
    pub ticks: Vec<Tick>,
}

/// Gets initialized ticks in range for a pool.
///
/// Given a chain id, a concentrated liquidity pool id and an amount of
/// surrounding ticks to fetch (starting from the currently active tick), gets
/// all the initialized ticks in the range plus data regarding the current tick.
/// This data can be used to render a liquidity density chart.
#[utoipa::path(
    get,
    operation_id = "get-initialized-ticks-v2",
    path = "/initialized-ticks/{chainType}/{chainId}/{poolId}",
    tag = "Ticks",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("poolId" = AmmPoolId, Path, description = "The id of the targeted pool. This must be a concentrated liquidity pool."),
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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, pool_id)): Path<(ChainType, i32, AmmPoolId)>,
    AxumQuery(query): AxumQuery<InitializedTicksQuery>,
) -> Result<Json<InitializedTicksResponse>, ApiError> {
    if query.surrounding_ticks_amount < 0
        || query.surrounding_ticks_amount > MAX_SURROUNDING_TICKS_AMOUNT
    {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid surrounding ticks amount given: {}, the maximum is {}",
                query.surrounding_ticks_amount, MAX_SURROUNDING_TICKS_AMOUNT
            ),
            cause: None,
        });
    }

    let active_tick = call_context
        .resolver
        .resolve_amm_pool_active_tick(chain_type, chain_id, pool_id)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not fetch active tick for pool with address {pool_id} for chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    let range_from = active_tick.idx - query.surrounding_ticks_amount;
    let range_to = active_tick.idx + query.surrounding_ticks_amount;
    let ticks = call_context
        .resolver
        .resolve_amm_pool_ticks_in_range(chain_type, chain_id, pool_id, range_from, range_to)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not fetch ticks in range {range_from} to {range_to} for pool {pool_id} in chain with id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(InitializedTicksResponse {
        active_tick: ActiveTick {
            idx: active_tick.idx,
            liquidity: active_tick.liquidity.into(),
        },
        ticks: ticks
            .into_iter()
            .map(|tick| Tick {
                idx: tick.idx,
                liquidity_net: tick.liquidity_net.into(),
            })
            .collect(),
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
    /// The active tick
    pub active_tick: ActiveTick,
    #[schema(value_type = String, example = "1000000")]
    /// The liquidity in range
    pub liquidity: SerdeU256,
}

/// Gets current and liquidity in a range for a pool.
///
/// Given a chain id, a tick range and a pool id for a concentrated liquidity pool,
/// fetches its currently active liquidity and the liquidity in the given range.
#[utoipa::path(
    get,
    operation_id = "get-liquidities-in-range-v2",
    path = "/liquidities-in-range/{chainType}/{chainId}/{poolId}",
    tag = "Ticks",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("poolId" = AmmPoolId, Path, description = "The id of the targeted pool. This must be a concentrated liquidity pool."),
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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, pool_id)): Path<(ChainType, i32, AmmPoolId)>,
    AxumQuery(query): AxumQuery<LiquidityInRangeQuery>,
) -> Result<Json<LiquidityInRangeResponse>, ApiError> {
    let range = query.to - query.from;
    if range <= 0 || range > MAX_RANGE_TICKS_AMOUNT {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid range given: {range} (the maximum allowed is {MAX_RANGE_TICKS_AMOUNT})"
            ),
            cause: None,
        });
    }

    let ActiveTickAndLiquidityInRange {
        active_tick,
        liquidity_in_range,
    } = call_context
        .resolver
        .resolve_amm_pool_active_tick_and_liquidity_in_range(
            chain_type, chain_id, pool_id, query.from, query.to,
        )
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not fetch active tick and liquidity in range {} -> {} for pool {} in chain with id {}",
                query.from, query.to, pool_id, chain_id
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(LiquidityInRangeResponse {
        active_tick: ActiveTick {
            idx: active_tick.idx,
            liquidity: active_tick.liquidity.into(),
        },
        liquidity: liquidity_in_range.liquidity.into(),
    }))
}
