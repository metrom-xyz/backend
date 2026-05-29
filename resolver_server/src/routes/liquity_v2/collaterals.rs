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
use metrom_resolver_commons::LiquityV2Collateral;
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<String, Vec<Address>>>>,
) -> Result<
    Json<ByChainTypeAndId<HashMap<String, HashMap<Address, LiquityV2Collateral>>>>,
    ApiError,
> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, brands_and_collaterals) in chains {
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
                    .liquity_v2
                    .resolve_collaterals(
                        brands_and_collaterals
                            .into_iter()
                            .map(|(brand, collaterals)| {
                                let collaterals: HashSet<Address> =
                                    collaterals.into_iter().collect();
                                (brand, collaterals)
                            })
                            .collect(),
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &call_context.covalent_resolver,
                        &chain_resolvers.prices,
                        &chain_resolvers.tokens,
                        &chain_call_context.chain_adapter_client,
                    )
                    .map_ok(move |collaterals| (chain_type, chain_id, collaterals)),
            );
        }
    }

    let mut collaterals: ByChainTypeAndId<HashMap<String, HashMap<Address, LiquityV2Collateral>>> =
        HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_collaterals) = result?;
        collaterals
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_collaterals);
    }

    Ok(Json(collaterals))
}
