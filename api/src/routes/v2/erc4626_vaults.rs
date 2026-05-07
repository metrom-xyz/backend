use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
};
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
};
use metrom_resolver_client::{Erc4626VaultMetadata, Erc4626VaultSummary};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::types::call_context::CallContext;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Erc4626Protocol {
    /// The protocol's brand identifier (used as a path segment for the
    /// vaults-list endpoint).
    pub brand: String,
}

/// Lists ERC-4626 protocols (brands) registered for a chain.
#[utoipa::path(
    get,
    operation_id = "get-erc4626-protocols-v2",
    path = "/erc4626-protocols/{chainType}/{chainId}",
    tag = "ERC-4626",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
    ),
    responses(
        (status = 200, description = "Registered ERC-4626 protocols on the chain.", body = Vec<Erc4626Protocol>)
    )
)]
pub async fn get_protocols(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id)): Path<(ChainType, i32)>,
) -> Result<Json<Vec<Erc4626Protocol>>, ApiError> {
    let brands = call_context
        .resolver
        .resolve_erc4626_brands_in_chain(chain_type, chain_id)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve ERC-4626 protocols on chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    let protocols: Vec<Erc4626Protocol> = brands
        .into_iter()
        .map(|brand| Erc4626Protocol { brand })
        .collect();

    Ok(Json(protocols))
}

/// Lists vaults registered for a given ERC-4626 protocol on a chain.
#[utoipa::path(
    get,
    operation_id = "get-erc4626-vaults-v2",
    path = "/erc4626-protocols/{chainType}/{chainId}/{brand}/vaults",
    tag = "ERC-4626",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The protocol brand (e.g. yearn)."),
    ),
    responses(
        (status = 200, description = "Vaults available for the brand.", body = Vec<Erc4626VaultSummary>)
    )
)]
pub async fn get_vaults(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand)): Path<(ChainType, i32, String)>,
) -> Result<Json<Vec<Erc4626VaultSummary>>, ApiError> {
    let vaults = call_context
        .resolver
        .resolve_erc4626_vaults_in_chain_for_brand(chain_type, chain_id, brand.clone())
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve ERC-4626 vaults for brand {brand} on chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(vaults))
}

/// Returns metadata for a single vault.
#[utoipa::path(
    get,
    operation_id = "get-erc4626-vault-v2",
    path = "/erc4626-protocols/{chainType}/{chainId}/{brand}/vaults/{vault}",
    tag = "ERC-4626",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The protocol brand (e.g. yearn)."),
        ("vault" = String, Path, description = "The vault's share token address."),
    ),
    responses(
        (status = 200, description = "Vault metadata.", body = Erc4626VaultMetadata)
    )
)]
pub async fn get_vault(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand, vault)): Path<(ChainType, i32, String, Address)>,
) -> Result<Json<Erc4626VaultMetadata>, ApiError> {
    let metadata = call_context
        .resolver
        .resolve_erc4626_vault_in_chain_for_brand(chain_type, chain_id, brand.clone(), vault)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve ERC-4626 vault {vault} for brand {brand} on chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;

    Ok(Json(metadata))
}
