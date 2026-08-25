use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address as B160Address;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use metrom_chain_adapter_commons::ConcentratedLiquidityAmmPool;
use metrom_commons::{
    http::ApiError,
    types::{address::Address, amm::Amm, amm_pool_id::AmmPoolId},
    utils::decode_vector_query,
};
use serde::Deserialize;

use crate::types::context::CallContext;

#[derive(Deserialize)]
pub struct FetchConcentratedAmmPoolsQuery {
    ids: String,
    amm: Amm,
}

pub async fn fetch_concentrated(
    State(call_context): State<Arc<CallContext>>,
    Path(chain_id): Path<i32>,
    Query(query): Query<FetchConcentratedAmmPoolsQuery>,
) -> Result<Json<HashMap<AmmPoolId, ConcentratedLiquidityAmmPool>>, ApiError> {
    let chain_context = call_context
        .chain_context
        .get(&chain_id)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with id {chain_id}"),
            cause: None,
        })?;

    match query.amm {
        Amm::UniswapV3 | Amm::PancakeV3 | Amm::Velodrome => {}
        Amm::AlgebraIntegral
        | Amm::Croc
        | Amm::Carbon
        | Amm::Nuri
        | Amm::Izumi
        | Amm::Curve
        | Amm::BalancerV3
        | Amm::Lithos
        | Amm::Hyperion
        | Amm::Thala
        | Amm::Stabull
        | Amm::UniswapV4
        | Amm::Orca
        | Amm::Cetus => {
            return Err(ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "AMM {} does not expose the Uniswap v3 style concentrated pool interface",
                    query.amm
                ),
                cause: None,
            });
        }
    }

    let ids = decode_vector_query::<AmmPoolId>(query.ids).map_err(|cause| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: "Could not decode ids query".into(),
        cause: Some(cause.into()),
    })?;

    let mut addresses = HashSet::with_capacity(ids.len());
    for id in &ids {
        addresses.insert(Address::from(*id).as_b160().map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Pool id {id} is not an EVM address"),
            cause: Some(cause),
        })?);
    }

    let pools = chain_context
        .resolvers
        .amm_pools
        .resolve_concentrated(addresses)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve concentrated liquidity pools in chain with id {chain_id} for ids {ids:?}"
            ),
            cause: Some(cause),
        })?;

    Ok(Json(
        pools
            .into_iter()
            .map(|(address, pool)| (Address::from(address).into(), pool))
            .collect(),
    ))
}
