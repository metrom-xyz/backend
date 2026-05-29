use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{Json, extract::State};
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address},
};
use metrom_resolver_commons::LpTokenExtension;
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<Vec<Address>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<Address, LpTokenExtension>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, addresses) in chains {
            let chain_call_context = call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
                    cause: Some(cause),
                })?;
            let addresses: HashSet<Address> = addresses.into_iter().collect();
            let prices_resolver = &chain_call_context.resolvers.prices;

            futures.push(async move {
                let extensions = chain_call_context
                    .resolvers
                    .tokens
                    .resolve_lp_token_extensions(addresses, prices_resolver)
                    .await;
                (chain_type, chain_id, extensions)
            });
        }
    }

    let mut out: ByChainTypeAndId<HashMap<Address, LpTokenExtension>> = HashMap::new();
    while let Some((chain_type, chain_id, extensions)) = futures.next().await {
        out.entry(chain_type)
            .or_default()
            .insert(chain_id, extensions);
    }

    Ok(Json(out))
}
