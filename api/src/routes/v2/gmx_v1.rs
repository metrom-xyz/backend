use std::{collections::HashSet, sync::Arc};

use axum::{
    Json,
    extract::{Path, State},
};
use metrom_commons::{
    http::ApiError,
    types::{chain_scoped_address::ChainScopedAddress, chain_type::ChainType},
};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::types::{call_context::CallContext, utoipa::GmxV1Collateral};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetGmxV1CollateralsResponse {
    /// The collaterals
    collaterals: Vec<GmxV1Collateral>,
}

/// Gets GMX v1 collaterals.
///
/// Given a chain id and a GMX v1 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-gmx-v1-collaterals-v2",
    path = "/gmx-v1/{chainType}/{chainId}/{brand}/collaterals",
    tag = "GMX v1",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The GMX v1 brand."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified GMX v1 brand in the target chain.",
            body = GetGmxV1CollateralsResponse
        )
    )
)]
pub async fn get_collaterals(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand)): Path<(ChainType, i32, String)>,
) -> Result<Json<GetGmxV1CollateralsResponse>, ApiError> {
    let mut brands = HashSet::new();
    brands.insert(brand.clone());

    let mut raw_collaterals = call_context
        .resolver
        .resolve_all_gmx_v1_collaterals_in_chain(chain_type, chain_id, brands)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve GMX v1 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand}"
            ),
            cause: Some(cause.into()),
        })?;

    let raw_collaterals = raw_collaterals.remove(&brand).ok_or_else(|| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!(
            "No resolved collateral for brand {brand} in chain with type {chain_type} and id {chain_id}"
        ),
        cause: None,
    })?;

    let mut collaterals: Vec<GmxV1Collateral> = Vec::with_capacity(raw_collaterals.len());
    for (address, collateral) in raw_collaterals.into_iter() {
        collaterals.push(GmxV1Collateral {
            address: ChainScopedAddress::new(chain_type, address),
            decimals: collateral.decimals,
            symbol: collateral.symbol,
            name: collateral.name,
            tvl: collateral.tvl.into(),
            usd_tvl: collateral.usd_tvl,
        });
    }

    Ok(Json(GetGmxV1CollateralsResponse { collaterals }))
}
