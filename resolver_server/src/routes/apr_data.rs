use std::{collections::HashMap, sync::Arc};

use alloy::primitives::B256;
use axum::{Json, extract::State};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{http::ApiError, types::ByChainTypeAndId};
use metrom_resolver_commons::{AprData, CampaignAprDataSelector};
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<B256, CampaignAprDataSelector>>>,
) -> Result<Json<ByChainTypeAndId<AprData>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, selector) in chains {
            let chain_call_context = call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
                    cause: Some(cause),
                })?;
            futures.push(
                chain_call_context
                    .resolvers
                    .apr_data
                    .resolve_apr_data(
                        selector,
                        &chain_call_context.chain_adapter_client,
                        &chain_call_context.resolvers.tokens,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &call_context.covalent_resolver,
                        &chain_call_context.resolvers.prices,
                        &chain_call_context.resolvers.amm,
                        &chain_call_context.resolvers.liquity_v2,
                        &chain_call_context.resolvers.gmx_v1,
                        &chain_call_context.resolvers.aave_v3,
                        &chain_call_context.resolvers.odyssey,
                        &chain_call_context.resolvers.erc4626,
                        &chain_call_context.resolvers.addresses,
                    )
                    .map_ok(move |apr_datas| (chain_type, chain_id, apr_datas)),
            );
        }
    }

    let mut apr_datas: ByChainTypeAndId<AprData> = HashMap::new();
    while let Some(result) = futures.next().await {
        match result {
            Ok((chain_type, chain_id, resolved_apr_datas)) => {
                apr_datas
                    .entry(chain_type)
                    .or_default()
                    .insert(chain_id, resolved_apr_datas);
            }
            Err(err) => {
                tracing::warn!(
                    "Could not resolve APR data for a chain, omitting from response: {err:?}"
                );
            }
        }
    }

    Ok(Json(apr_datas))
}
