use std::{collections::HashMap, sync::Arc};

use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address},
    unwrap_or_api_error,
};
use reqwest_middleware::reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, addresses) in chains {
            futures.push(
                unwrap_or_api_error!(
                    call_context.by_chain_type_and_id(chain_type, chain_id),
                    StatusCode::BAD_REQUEST,
                    "Unsupported chain with type {chain_type} and id {chain_id}"
                )
                .resolvers
                .multisigs
                .resolve(addresses.into_iter().collect())
                .map_ok(move |multisigs| (chain_type, chain_id, multisigs)),
            );
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<Address, bool>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, multisigs) = result?;
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(multisigs);
    }

    Ok(warp::reply::json(&resolved))
}
