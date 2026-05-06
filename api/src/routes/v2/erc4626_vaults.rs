use std::sync::Arc;

use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_client::{Erc4626VaultMetadata, Erc4626VaultSummary};
use reqwest_middleware::reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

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
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    let brands = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_erc4626_brands_in_chain(chain_type, chain_id)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve ERC-4626 protocols on chain with type {chain_type} and id {chain_id}"
    );

    let protocols: Vec<Erc4626Protocol> = brands
        .into_iter()
        .map(|brand| Erc4626Protocol { brand })
        .collect();

    Ok(warp::reply::json(&protocols))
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
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
) -> Result<impl Reply, Rejection> {
    let vaults = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_erc4626_vaults_in_chain_for_brand(chain_type, chain_id, brand.clone())
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve ERC-4626 vaults for brand {brand} on chain with type {chain_type} and id {chain_id}"
    );

    Ok(warp::reply::json(&vaults))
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
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
    vault: Address,
) -> Result<impl Reply, Rejection> {
    let metadata = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_erc4626_vault_in_chain_for_brand(chain_type, chain_id, brand.clone(), vault)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve ERC-4626 vault {vault} for brand {brand} on chain with type {chain_type} and id {chain_id}"
    );

    Ok(warp::reply::json(&metadata))
}
