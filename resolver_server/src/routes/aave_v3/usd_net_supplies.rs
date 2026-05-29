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
    types::{ByChainTypeAndId, address::Address},
};
use metrom_resolver_commons::AaveV3UsdNetSupplySelector;
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

#[allow(clippy::type_complexity)]
pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<
        ByChainTypeAndId<HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>>>,
    >,
) -> Result<
    Json<ByChainTypeAndId<HashMap<String, HashMap<Address, HashMap<AaveV3UsdNetSupplySelector, f64>>>>>,
    ApiError,
> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, filters) in chains {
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
                    .aave_v3
                    .resolve_usd_net_supplies(
                        filters,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &call_context.covalent_resolver,
                        &chain_resolvers.prices,
                        &chain_resolvers.tokens,
                        &chain_call_context.chain_adapter_client,
                    )
                    .map_ok(move |usd_net_supplies| (chain_type, chain_id, usd_net_supplies)),
            );
        }
    }

    let mut usd_net_supplies: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashMap<AaveV3UsdNetSupplySelector, f64>>>,
    > = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_usd_net_supplies) = result?;
        usd_net_supplies
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_usd_net_supplies);
    }

    Ok(Json(usd_net_supplies))
}
