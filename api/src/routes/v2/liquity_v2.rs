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

use crate::types::{call_context::CallContext, utoipa::LiquityV2Collateral};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetLiquityV2CollateralsResponse {
    /// The collaterals
    collaterals: Vec<LiquityV2Collateral>,
}

/// Gets Liquity v2 collaterals.
///
/// Given a chain id and a Liquity v2 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-liquity-2-collaterals-v2",
    path = "/liquity-v2/{chainType}/{chainId}/{brand}/collaterals",
    tag = "Liquity v2",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Liquity v2 brand."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified Liquity v2 brand in the target chain.",
            body = GetLiquityV2CollateralsResponse
        )
    )
)]
pub async fn get_collaterals(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand)): Path<(ChainType, i32, String)>,
) -> Result<Json<GetLiquityV2CollateralsResponse>, ApiError> {
    let mut brands = HashSet::new();
    brands.insert(brand.clone());

    let mut raw_collaterals = call_context
        .resolver
        .resolve_all_liquity_v2_collaterals_in_chain(chain_type, chain_id, brands)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve Liquity v2 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand}"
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

    let mut collaterals: Vec<LiquityV2Collateral> = Vec::with_capacity(raw_collaterals.len());
    for (address, collateral) in raw_collaterals.into_iter() {
        collaterals.push(LiquityV2Collateral {
            address: ChainScopedAddress::new(chain_type, address),
            decimals: collateral.decimals,
            symbol: collateral.symbol.clone(),
            name: collateral.name.clone(),
            usd_price: collateral.usd_price,
            tvl: collateral.tvl.into(),
            usd_tvl: collateral.usd_tvl,
            minted_debt: collateral.minted_debt,
            stability_pool_debt: collateral.stability_pool_debt,
        });
    }

    Ok(Json(GetLiquityV2CollateralsResponse { collaterals }))
}
