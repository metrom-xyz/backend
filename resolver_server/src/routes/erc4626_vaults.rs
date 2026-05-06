use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_commons::{Erc4626VaultMetadata, Erc4626VaultSummary};
use reqwest_middleware::reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve_brands(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    let chain_call_context = unwrap_or_api_error!(
        call_context.by_chain_type_and_id(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with type {chain_type} and id {chain_id}"
    );

    Ok(warp::reply::json(
        &chain_call_context.resolvers.erc4626_vaults.resolve_brands(),
    ))
}

pub async fn resolve_vaults(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashSet<String>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, brands) in chains {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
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
        let (chain_type, chain_id, brand, summaries) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve ERC-4626 vaults"
        );
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(brand, summaries.as_ref().clone());
    }

    Ok(warp::reply::json(&resolved))
}

pub async fn resolve_vault(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<String, HashSet<Address>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, brands) in chains {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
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
        let (chain_type, chain_id, brand, vault, metadata) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve ERC-4626 vault metadata"
        );
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .entry(brand)
            .or_default()
            .insert(vault, metadata);
    }

    Ok(warp::reply::json(&resolved))
}
