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
use metrom_resolver_commons::AddressClassification;
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<Vec<Address>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<Address, AddressClassification>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, addresses) in chains {
            let chain_context = call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?;

            futures.push(
                chain_context
                    .resolvers
                    .addresses
                    .resolve(
                        addresses.into_iter().collect(),
                        &chain_context.chain_adapter_client,
                    )
                    .map_ok(move |classifications| (chain_type, chain_id, classifications)),
            );
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<Address, AddressClassification>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, classifications) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not classify addresses".into(),
            cause: Some(cause),
        })?;
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(classifications);
    }

    Ok(Json(resolved))
}
