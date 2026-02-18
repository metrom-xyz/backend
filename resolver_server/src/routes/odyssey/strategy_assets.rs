use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address, serde::SerdeNativeI32},
    unwrap_or_api_error,
};
use metrom_resolver_commons::OdysseyStrategyAsset;
use reqwest_middleware::reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, strategy_assets) in chains.into_iter() {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            futures.push(
                chain_resolvers
                    .odyssey
                    .resolve_strategy_assets(
                        strategy_assets,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &chain_resolvers.prices,
                    )
                    .map_ok(move |strategy_assets| (chain_type, chain_id, strategy_assets)),
            );
        }
    }

    #[allow(clippy::type_complexity)]
    let mut strategy_assets: ByChainTypeAndId<
        HashMap<String, HashMap<SerdeNativeI32, HashMap<Address, OdysseyStrategyAsset>>>,
    > = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_strategy_assets) = result?;
        strategy_assets
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_strategy_assets.into_iter());
    }

    Ok(warp::reply::json(&strategy_assets))
}
