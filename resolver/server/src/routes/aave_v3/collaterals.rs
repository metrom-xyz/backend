use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address},
    unwrap_or_api_error,
};
use metrom_resolver_commons::AaveV3Collateral;
use reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<String, HashMap<Address, Vec<Address>>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, brands_and_markets) in chains.into_iter() {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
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

    #[allow(clippy::type_complexity)]
    let mut collaterals: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashMap<Address, AaveV3Collateral>>>,
    > = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_collaterals) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve collaterals"
        );
        collaterals
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_collaterals.into_iter());
    }

    Ok(warp::reply::json(&collaterals))
}
