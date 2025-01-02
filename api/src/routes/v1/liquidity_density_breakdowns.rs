use std::sync::Arc;

use alloy::primitives::{Address, BigIntConversionError};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    routes::v1::error::{ApiError, GetRewardTokensError},
    subgraph::concentrated_liquidity_amm::TickInRange,
    types::{CallContext, UtoipaAddress, UtoipaI256, UtoipaU256},
};

use super::error::GetLiquidityDensityBreakdownsError;

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Query {
    /// The amount of ticks to fetch surrounding the central "current" tick.
    pub surrounding_ticks_amount: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Tick {
    pub idx: i32,
    pub liquidity_gross: UtoipaU256,
    pub liquidity_net: UtoipaI256,
}

impl TryFrom<TickInRange> for Tick {
    type Error = BigIntConversionError;

    fn try_from(value: TickInRange) -> Result<Self, Self::Error> {
        Ok(Self {
            idx: value.idx.0.try_into()?,
            liquidity_gross: value.liquidity_gross.0.into(),
            liquidity_net: value.liquidity_net.0.into(),
        })
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub current_tick: i32,
    pub ticks: Vec<Tick>,
}

/// Gets liquidity density chart data for a pool.
///
/// Given a chain id, a dex and a a concentrated liquidity pool address and an amount of
/// surrounding ticks to fetch, gets all the ticks in the range plus the current tick.
/// This data can be used to render a liquidity density chart.
#[utoipa::path(
    get,
    path = "/liquidity-density-breakdowns/{chainId}/{dex}/{poolAddress}",
    tag = "Liquidity density breakdowns",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("dex" = String, Path, description = "The dex \"owning\" the pool."),
        ("poolAddress" = UtoipaAddress, Path, description = "The address of the targeted pool. This must be a concentrated liquidity pool."),
        Query
    ),
    responses(
        (status = 200, description = "A list of active ticks and the current tick of the pool on the target chain.", body = Response)
    )
)]
pub async fn get_liquidity_density_breakdowns(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
    pool_address: Address,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let subgraph_client = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(warp::reject::custom(ApiError::GetRewardTokens(
            chain_id,
            GetRewardTokensError::UnsupportedChain,
        )))?
        .concentrated_liquidity_amm_subgraph_clients
        .get(&dex)
        .ok_or(warp::reject::custom(
            ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                dex.clone(),
                pool_address,
                GetLiquidityDensityBreakdownsError::GetSubgraphClient,
            ),
        ))?;

    let current_tick = subgraph_client
        .fetch_pool_tick(pool_address)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                dex.clone(),
                pool_address,
                GetLiquidityDensityBreakdownsError::GetCurrentTick(err),
            ))
        })?
        .ok_or(warp::reject::custom(
            ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                dex.clone(),
                pool_address,
                GetLiquidityDensityBreakdownsError::NoCurrentTick,
            ),
        ))?;

    let ticks = subgraph_client
        .fetch_pool_ticks_in_range(pool_address, current_tick, query.surrounding_ticks_amount)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                dex.clone(),
                pool_address,
                GetLiquidityDensityBreakdownsError::GetSurroundingTicks(err),
            ))
        })?;

    let mut ticks_in_range = vec![];
    for tick in ticks.into_iter() {
        ticks_in_range.push(tick.try_into().map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                dex.clone(),
                pool_address,
                GetLiquidityDensityBreakdownsError::ConvertSurroundingTick(err),
            ))
        })?);
    }

    Ok(warp::reply::json(&Response {
        current_tick: current_tick.try_into().map_err(|err| {
            warp::reject::custom(ApiError::GetLiquidityDensityBreakdowns(
                chain_id,
                dex,
                pool_address,
                GetLiquidityDensityBreakdownsError::ConvertCurrentTick(err),
            ))
        })?,
        ticks: ticks_in_range,
    }))
}
