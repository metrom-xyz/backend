use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
};
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
};
use metrom_resolver_client::ResolveError;
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::types::{call_context::CallContext, utoipa::Erc4626Vault};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetVaultsResponse {
    /// The ERC-4626 vaults
    vaults: Vec<Erc4626Vault>,
}

/// Gets all ERC-4626 vaults for a brand on a chain.
///
/// Given a chain and a brand, returns the full list of ERC-4626 vaults with
/// their metadata and USD TVL, sorted by USD TVL descending.
#[utoipa::path(
    get,
    operation_id = "get-erc4626-vaults-v2",
    path = "/erc4626/{chainType}/{chainId}/{brand}/vaults",
    tag = "ERC-4626",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The targeted ERC-4626 protocol brand."),
    ),
    responses(
        (
            status = 200,
            description = "The full list of ERC-4626 vaults for the targeted brand on the target chain.",
            body = GetVaultsResponse
        )
    )
)]
pub async fn get_vaults(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand)): Path<(ChainType, i32, String)>,
) -> Result<Json<GetVaultsResponse>, ApiError> {
    let resolved = call_context
        .resolver
        .get_all_erc4626_vaults_with_usd_tvls(chain_type, chain_id, brand.clone())
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve ERC-4626 vaults for brand {brand} on chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    let mut vaults: Vec<Erc4626Vault> = resolved
        .into_values()
        .map(|vault| Erc4626Vault {
            address: vault.address,
            name: vault.name,
            symbol: vault.symbol,
            asset: vault.asset,
            asset_decimals: vault.asset_decimals,
            total_assets: vault.total_assets.into(),
            usd_tvl: vault.usd_tvl,
        })
        .collect();
    vaults.sort_by(|a, b| {
        b.usd_tvl
            .partial_cmp(&a.usd_tvl)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    Ok(Json(GetVaultsResponse { vaults }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetVaultResponse {
    /// The ERC-4626 vault
    vault: Erc4626Vault,
}

/// Gets a specific ERC-4626 vault by brand and address.
///
/// Given a chain, brand and vault share token address, resolves the vault.
/// Returns 404 if the vault cannot be resolved or is not registered.
#[utoipa::path(
    get,
    operation_id = "get-erc4626-vault-v2",
    path = "/erc4626/{chainType}/{chainId}/{brand}/vaults/{vault}",
    tag = "ERC-4626",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The targeted ERC-4626 protocol brand."),
        ("vault" = String, Path, description = "The vault's share token address."),
    ),
    responses(
        (
            status = 200,
            description = "The resolved ERC-4626 vault with metadata and USD TVL.",
            body = GetVaultResponse
        ),
        (status = 404, description = "The vault could not be resolved.")
    )
)]
pub async fn get_vault(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand, vault)): Path<(ChainType, i32, String, Address)>,
) -> Result<Json<GetVaultResponse>, ApiError> {
    let resolved = match call_context
        .resolver
        .resolve_erc4626_vault_in_chain_for_brand_and_address(
            chain_type,
            chain_id,
            brand.clone(),
            vault,
        )
        .await
    {
        Ok(vault) => vault,
        Err(ResolveError::Missing) => {
            return Err(ApiError {
                status: StatusCode::NOT_FOUND,
                message: format!(
                    "No ERC-4626 vault {vault} for brand {brand} on chain with type {chain_type} and id {chain_id}"
                ),
                cause: None,
            });
        }
        Err(_) => {
            return Err(ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not get ERC-4626 vault {vault} for brand {brand} on chain with type {chain_type} and id {chain_id}"
                ),
                cause: None,
            });
        }
    };

    Ok(Json(GetVaultResponse {
        vault: Erc4626Vault {
            address: resolved.address,
            name: resolved.name,
            symbol: resolved.symbol,
            asset: resolved.asset,
            asset_decimals: resolved.asset_decimals,
            total_assets: resolved.total_assets.into(),
            usd_tvl: resolved.usd_tvl,
        },
    }))
}
