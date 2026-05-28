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

use crate::types::{call_context::CallContext, utoipa::OdysseyStrategyAsset};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetOdysseyStrategyAssetsResponse {
    /// The assets
    assets: Vec<OdysseyStrategyAsset>,
}

/// Gets Odyssey strategy assets.
///
/// Given a chain type/id and an Odyssey brand and strategy id, gets its assets.
#[utoipa::path(
    get,
    operation_id = "get-odyssey-strategy-assets",
    path = "/odyssey/{chainType}/{chainId}/{brand}/{strategyId}/assets",
    tag = "Odyssey",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Odyssey brand."),
        ("strategyId" = i32, Path, description = "The Odyssey strategy id."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of assets for the specified Odyssey strategy in the target chain.",
            body = GetOdysseyStrategyAssetsResponse
        )
    )
)]
pub async fn get_assets(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand, strategy_id)): Path<(ChainType, i32, String, i32)>,
) -> Result<Json<GetOdysseyStrategyAssetsResponse>, ApiError> {
    let raw_assets = call_context
        .resolver
        .resolve_odyssey_strategy_assets_in_chain_for_brand_and_strategy_id(
            chain_type,
            chain_id,
            brand.clone(),
            strategy_id,
            HashSet::new(),
        )
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve Odyssey strategy assets in chain with type {chain_type} and id {chain_id} for brand {brand} and strategy id {strategy_id}"
            ),
            cause: Some(cause.into()),
        })?;

    let mut assets: Vec<OdysseyStrategyAsset> = Vec::with_capacity(raw_assets.len());
    for (address, asset) in raw_assets {
        assets.push(OdysseyStrategyAsset {
            address: ChainScopedAddress::new(chain_type, address),
            decimals: asset.decimals,
            symbol: asset.symbol,
            name: asset.name,
            total_deposited: asset.total_deposited.into(),
            usd_total_deposited: asset.usd_total_deposited,
            total_allocated: asset.total_allocated.into(),
            usd_total_allocated: asset.usd_total_allocated,
        });
    }

    Ok(Json(GetOdysseyStrategyAssetsResponse { assets }))
}
