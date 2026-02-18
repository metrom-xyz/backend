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
use metrom_resolver_commons::AaveV3UsdNetSupplySelector;
use reqwest_middleware::reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, filters) in chains.into_iter() {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            futures.push(
                chain_resolvers
                    .aave_v3
                    .resolve_usd_net_supplies(
                        filters,
                        &call_context.coingecko_resolver,
                        &call_context.defillama_resolver,
                        &chain_resolvers.prices,
                    )
                    .map_ok(move |usd_net_supplies| (chain_type, chain_id, usd_net_supplies)),
            );
        }
    }

    #[allow(clippy::type_complexity)]
    let mut usd_net_supplies: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashMap<AaveV3UsdNetSupplySelector, f64>>>,
    > = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_usd_net_supplies) = result?;
        usd_net_supplies
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_usd_net_supplies.into_iter());
    }

    Ok(warp::reply::json(&usd_net_supplies))
}
