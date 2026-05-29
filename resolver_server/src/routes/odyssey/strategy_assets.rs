use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{Json, extract::State};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address, serde::SerdeNativeI32},
};
use metrom_resolver_commons::OdysseyStrategyAsset;
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

#[allow(clippy::type_complexity)]
pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>>>,
) -> Result<
    Json<
        ByChainTypeAndId<
            HashMap<String, HashMap<SerdeNativeI32, HashMap<Address, OdysseyStrategyAsset>>>,
        >,
    >,
    ApiError,
> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, strategy_assets) in chains {
            let chain_call_context = call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?;
            let chain_resolvers = &chain_call_context.resolvers;

            futures.push(
                chain_resolvers
                    .odyssey
                    .resolve_strategy_assets(
                        strategy_assets,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &call_context.covalent_resolver,
                        &chain_resolvers.prices,
                        &chain_resolvers.tokens,
                        &chain_call_context.chain_adapter_client,
                    )
                    .map_ok(move |strategy_assets| (chain_type, chain_id, strategy_assets)),
            );
        }
    }

    let mut strategy_assets: ByChainTypeAndId<
        HashMap<String, HashMap<SerdeNativeI32, HashMap<Address, OdysseyStrategyAsset>>>,
    > = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_strategy_assets) = result?;
        strategy_assets
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_strategy_assets);
    }

    Ok(Json(strategy_assets))
}
