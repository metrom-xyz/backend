use std::{collections::HashSet, sync::Arc};

use axum::{
    Json,
    extract::{Path, Query, State},
};
use metrom_commons::{
    http::ApiError,
    types::{
        address::Address, chain_scoped_address::ChainScopedAddress, chain_type::ChainType,
    },
    utils::decode_vector_query,
};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::types::{call_context::CallContext, utoipa::AaveV3Collateral};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetAaveV3CollateralsResponse {
    /// The collaterals
    collaterals: Vec<AaveV3Collateral>,
}

/// Gets Aave v3 collaterals.
///
/// Given a chain id and a Aave v3 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-aave-v3-collaterals",
    path = "/aave-v3/{chainType}/{chainId}/{brand}/{market}/collaterals",
    tag = "Aave v3",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Aave v3 brand."),
        ("market" = Address, Path, description = "The Aave v3 market."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified Aave v3 brand and market in the target chain.",
            body = GetAaveV3CollateralsResponse
        )
    )
)]
pub async fn get_collaterals(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand, market)): Path<(ChainType, i32, String, Address)>,
) -> Result<Json<GetAaveV3CollateralsResponse>, ApiError> {
    let raw_collaterals = call_context
        .resolver
        .resolve_aave_v3_collaterals_in_chain_for_brand_and_market(
            chain_type,
            chain_id,
            brand.clone(),
            market,
            HashSet::new(),
        )
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand} and market {market}"
            ),
            cause: Some(cause.into()),
        })?;

    let mut collaterals: Vec<AaveV3Collateral> = Vec::with_capacity(raw_collaterals.len());
    for (address, collateral) in raw_collaterals.into_iter() {
        collaterals.push(AaveV3Collateral {
            address: ChainScopedAddress::new(chain_type, address),
            decimals: collateral.decimals,
            symbol: collateral.symbol,
            name: collateral.name,
            supply: collateral.supply.into(),
            usd_supply: collateral.usd_supply,
            debt: collateral.debt.into(),
            usd_debt: collateral.usd_debt,
        });
    }

    Ok(Json(GetAaveV3CollateralsResponse { collaterals }))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct UsdNetSupplyQuery {
    /// The collateral for which to get the net supply.
    pub collateral: Address,
    /// The cross borrow collaterals blacklist.
    pub blacklisted_cross_borrow_collaterals: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetAaveV3UsdNetSupplyResponse {
    usd_net_supply: f64,
}

/// Gets Aave v3 USD net supply.
///
/// Given a chain id and a Aave v3 brand, market, collateral and cross borrow
/// collaterals blacklist get the calculated USD net supply.
#[utoipa::path(
    get,
    operation_id = "get-aave-v3-usd-net-supply",
    path = "/aave-v3/{chainType}/{chainId}/{brand}/{market}/usd-net-supplies",
    tag = "Aave v3",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Aave v3 brand."),
        ("market" = Address, Path, description = "The Aave v3 market."),
        UsdNetSupplyQuery
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified Aave v3 brand and market in the target chain.",
            body = GetAaveV3UsdNetSupplyResponse
        )
    )
)]
pub async fn get_usd_net_supply(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand, market)): Path<(ChainType, i32, String, Address)>,
    Query(query): Query<UsdNetSupplyQuery>,
) -> Result<Json<GetAaveV3UsdNetSupplyResponse>, ApiError> {
    let blacklisted_cross_borrow_collaterals: HashSet<Address> =
        if let Some(blacklisted_cross_borrow_collaterals) =
            query.blacklisted_cross_borrow_collaterals
        {
            decode_vector_query::<Address>(blacklisted_cross_borrow_collaterals).map_err(
                |cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: "Invalid cross borrow collaterals blacklist".into(),
                    cause: Some(cause.into()),
                },
            )?
        } else {
            HashSet::new()
        };

    let usd_net_supply = call_context
        .resolver
        .resolve_aave_v3_usd_net_supplies_in_chain_for_brand_market_and_collateral(
            chain_type,
            chain_id,
            brand.clone(),
            market,
            query.collateral,
            blacklisted_cross_borrow_collaterals.clone(),
        )
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve Aave v3 USD net supply in chain with type {} and id {} for brand {}, market {}, collateral {} with cross borrow collaterals blacklist {}",
                chain_type,
                chain_id,
                brand,
                market,
                query.collateral,
                blacklisted_cross_borrow_collaterals
                    .iter()
                    .map(|address| address.to_string())
                    .collect::<Vec<String>>()
                    .join(", ")
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(GetAaveV3UsdNetSupplyResponse { usd_net_supply }))
}
