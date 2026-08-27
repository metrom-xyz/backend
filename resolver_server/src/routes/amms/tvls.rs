use std::{collections::HashMap, sync::Arc};

use axum::{Json, extract::State};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, amm_pool_id::AmmPoolId},
};

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<Vec<AmmPoolId>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<AmmPoolId, f64>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, ids) in chains {
            let Ok(chain_resolvers_ctx) = call_context.by_chain_type_and_id(chain_type, chain_id)
            else {
                tracing::warn!(
                    "Unsupported chain with type {chain_type} and id {chain_id} requested, skipping it"
                );
                continue;
            };
            let chain_resolvers = &chain_resolvers_ctx.resolvers;

            futures.push(
                chain_resolvers
                    .amm
                    .resolve_pools(
                        ids.into_iter().collect(),
                        &chain_resolvers.prices,
                        true,
                        false,
                    )
                    .map_ok(move |tvls| (chain_type, chain_id, tvls)),
            );
        }
    }

    let mut tvls: ByChainTypeAndId<HashMap<AmmPoolId, f64>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_pools) = result?;

        let mut resolved_tvls = HashMap::new();
        for (address, pool) in resolved_pools {
            if let Some(usd_tvl) = pool.usd_tvl {
                resolved_tvls.insert(address, usd_tvl);
            }
        }

        tvls.entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_tvls);
    }

    Ok(Json(tvls))
}
