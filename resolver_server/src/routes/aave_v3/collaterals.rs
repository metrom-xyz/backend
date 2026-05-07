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
use metrom_resolver_commons::AaveV3Collateral;
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

#[allow(clippy::type_complexity)]
pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<String, HashMap<Address, Vec<Address>>>>>,
) -> Result<
    Json<ByChainTypeAndId<HashMap<String, HashMap<Address, HashMap<Address, AaveV3Collateral>>>>>,
    ApiError,
> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, brands_and_markets) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
                .resolvers;

            let mut deduped_brands_and_markets: HashMap<
                String,
                HashMap<Address, HashSet<Address>>,
            > = HashMap::new();
            for (brand, markets) in brands_and_markets {
                let by_brand = deduped_brands_and_markets.entry(brand).or_default();
                for (market, collaterals) in markets {
                    by_brand
                        .entry(market)
                        .or_default()
                        .extend(collaterals.into_iter());
                }
            }

            futures.push(
                chain_resolvers
                    .aave_v3
                    .resolve_collaterals(
                        deduped_brands_and_markets,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &chain_resolvers.prices,
                    )
                    .map_ok(move |collaterals| (chain_type, chain_id, collaterals)),
            );
        }
    }

    let mut collaterals: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashMap<Address, AaveV3Collateral>>>,
    > = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_collaterals) = result?;
        collaterals
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_collaterals.into_iter());
    }

    Ok(Json(collaterals))
}
