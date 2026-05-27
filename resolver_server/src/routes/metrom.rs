use std::{collections::HashMap, sync::Arc};

use alloy::primitives::B256;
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

pub async fn resolve_campaign_ids_by_owners(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<Vec<Address>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<Address, Vec<B256>>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, owners) in chains {
            let chain_context = call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
                    cause: Some(cause),
                })?;

            let resolver = chain_context.resolvers.metrom.as_ref().ok_or_else(|| ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "No metrom resolver configured for chain with type {chain_type} and id {chain_id}"
                ),
                cause: None,
            })?;

            futures.push(
                resolver
                    .resolve_campaign_ids_by_owners(owners.into_iter().collect())
                    .map_ok(move |entries| (chain_type, chain_id, entries)),
            );
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<Address, Vec<B256>>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, entries) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve campaign ids by owners".into(),
            cause: Some(cause),
        })?;
        let bucket = resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default();
        for (owner, ids) in entries {
            bucket.insert(owner, (*ids).clone());
        }
    }

    Ok(Json(resolved))
}
