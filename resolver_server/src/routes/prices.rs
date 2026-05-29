use std::{collections::HashMap, sync::Arc};

use axum::{Json, extract::State};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address},
};
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<Vec<Address>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<Address, f64>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, addresses) in chains {
            let chain_call_context = call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?;
            futures.push(
                chain_call_context
                    .resolvers
                    .prices
                    .resolve(
                        addresses.into_iter().collect(),
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &call_context.covalent_resolver,
                        &chain_call_context.resolvers.tokens,
                        &chain_call_context.chain_adapter_client,
                    )
                    .map_ok(move |prices| (chain_type, chain_id, prices)),
            );
        }
    }

    let mut prices: ByChainTypeAndId<HashMap<Address, f64>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_prices) = result?;
        prices
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_prices);
    }

    Ok(Json(prices))
}
