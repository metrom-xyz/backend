use std::{collections::HashMap, sync::Arc};

use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address},
    unwrap_or_api_error,
};
use metrom_resolver_commons::AddressClassification;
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
            let chain_context = unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            );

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
        let (chain_type, chain_id, classifications) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not classify addresses"
        );
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(classifications);
    }

    Ok(warp::reply::json(&resolved))
}
