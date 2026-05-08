use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path, Query, State},
};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use metrom_resolver_commons::{Erc4626Vault, ResolveErc4626VaultsQuery};
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Query(query): Query<ResolveErc4626VaultsQuery>,
    Json(body): Json<ByChainTypeAndId<HashMap<String, HashSet<Address>>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<String, HashMap<Address, Erc4626Vault>>>>, ApiError> {
    let with_usd_tvl = query.with_usd_tvls.unwrap_or(false);

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, brands_and_addresses) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
                    cause: Some(cause),
                })?
                .resolvers;

            futures.push(
                chain_resolvers
                    .erc4626
                    .resolve_vaults(
                        brands_and_addresses,
                        with_usd_tvl,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &chain_resolvers.prices,
                    )
                    .map_ok(move |vaults| (chain_type, chain_id, vaults)),
            );
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<String, HashMap<Address, Erc4626Vault>>> =
        HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, vaults) = result?;
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(vaults.into_iter());
    }

    Ok(Json(resolved))
}

pub async fn get_all_with_usd_tvls(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, brand)): Path<(ChainType, i32, String)>,
) -> Result<Json<HashMap<Address, Erc4626Vault>>, ApiError> {
    let chain_context = call_context
        .by_chain_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    let vaults = chain_context
        .resolvers
        .erc4626
        .resolve_all_vaults_with_usd_tvl(
            brand,
            &call_context.coingecko_resolver,
            &call_context.defillama_resolver,
            &chain_context.resolvers.prices,
        )
        .await?;

    Ok(Json(vaults))
}
