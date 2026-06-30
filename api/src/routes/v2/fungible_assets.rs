use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
};
use metrom_commons::{
    http::ApiError,
    types::{
        address::Address, chain_scoped_address::ChainScopedAddress, chain_type::ChainType,
        serde::SerdeU256,
    },
};
use metrom_resolver_client::ResolveError;
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::{types::call_context::CallContext, types::utoipa::ApiTokenDetails};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetFungibleAssetDataResponse {
    /// The resolved fungible asset's address
    address: ChainScopedAddress,
    /// The resolved fungible asset's name
    name: String,
    /// The resolved fungible asset's symbol
    symbol: String,
    /// The resolved fungible asset's decimals
    decimals: i32,
    #[schema(value_type = String, example = "10000000")]
    /// The value of the fungible asset's total supply
    total_supply: SerdeU256,
    /// The USD value of the fungible asset's total supply
    usd_total_supply: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Optional details describing what the asset represents
    /// (e.g. an AMM pool LP token). Absent for plain ERC20s.
    details: Option<ApiTokenDetails>,
}

/// Gets fungible asset data.
///
/// Given a chain type, a chain id and an address, gets generic data about a fungible asset.
/// In case the provided data does not identify a valid fungible asset, 404 will be returned.
#[utoipa::path(
    get,
    operation_id = "get-fungible-asset-data-v2",
    path = "/fungible-assets/{chainType}/{chainId}/{address}",
    tag = "Fungible assets",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("address" = String, Path, description = "The address of the fungible asset on the target chain."),
    ),
    responses(
        (
            status = 200,
            description = "Generic info for the fungible asset identified by the provided data.",
            body = GetFungibleAssetDataResponse
        ),
        (
            status = 404,
            description = "The provided data does not identify a valid fungible asset.",
        )
    )
)]
pub async fn get_fungible_asset_data(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, address)): Path<(ChainType, i32, Address)>,
) -> Result<Json<GetFungibleAssetDataResponse>, ApiError> {
    let resolved_token = match call_context
        .resolver
        .resolve_fungible_asset(chain_type, chain_id, address)
        .await
    {
        Ok(resolved) => resolved,
        Err(ResolveError::Missing) => {
            return Err(ApiError {
                status: StatusCode::NOT_FOUND,
                message: format!(
                    "Unsupported fungible asset {address} on chain with type {chain_type} and id {chain_id}"
                ),
                cause: None,
            });
        }
        Err(_) => {
            return Err(ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not resolve fungible asset for chain with type {chain_type}, id {chain_id} and address {address}"
                ),
                cause: None,
            });
        }
    };

    Ok(Json(GetFungibleAssetDataResponse {
        address: ChainScopedAddress::new(chain_type, address),
        symbol: resolved_token.symbol,
        name: resolved_token.name,
        decimals: resolved_token.decimals,
        total_supply: resolved_token.total_supply.into(),
        usd_total_supply: resolved_token.usd_total_supply,
        details: resolved_token
            .details
            .map(|details| ApiTokenDetails::from_resolver(chain_type, details)),
    }))
}
