use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path, State},
};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use metrom_resolver_commons::{Erc4626VaultMetadata, Erc4626VaultSummary};
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve_brands(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id)): Path<(ChainType, i32)>,
) -> Result<Json<Vec<String>>, ApiError> {
    let chain_call_context = call_context
        .by_chain_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    Ok(Json(
        chain_call_context.resolvers.erc4626_vaults.resolve_brands(),
    ))
}

pub async fn resolve_vaults(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashSet<String>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<String, Vec<Erc4626VaultSummary>>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, brands) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
                .resolvers;

            for brand in brands {
                futures.push(
                    chain_resolvers
                        .erc4626_vaults
                        .resolve_vaults(brand.clone())
                        .map_ok(move |summaries| (chain_type, chain_id, brand, summaries)),
                );
            }
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<String, Vec<Erc4626VaultSummary>>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, brand, summaries) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve ERC-4626 vaults".into(),
            cause: Some(cause),
        })?;
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(brand, summaries.as_ref().clone());
    }

    Ok(Json(resolved))
}

pub async fn resolve_vault(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<String, HashSet<Address>>>>,
) -> Result<
    Json<ByChainTypeAndId<HashMap<String, HashMap<Address, Erc4626VaultMetadata>>>>,
    ApiError,
> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, brands) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
                .resolvers;

            for (brand, vaults) in brands {
                for vault in vaults {
                    let brand = brand.clone();
                    futures.push(
                        chain_resolvers
                            .erc4626_vaults
                            .resolve_vault(brand.clone(), vault)
                            .map_ok(move |metadata| (chain_type, chain_id, brand, vault, metadata)),
                    );
                }
            }
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<String, HashMap<Address, Erc4626VaultMetadata>>> =
        HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, brand, vault, metadata) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve ERC-4626 vault metadata".into(),
            cause: Some(cause),
        })?;
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .entry(brand)
            .or_default()
            .insert(vault, metadata);
    }

    Ok(Json(resolved))
}
