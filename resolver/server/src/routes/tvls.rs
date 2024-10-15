use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use warp::{Rejection, Reply};

use crate::{
    errors::{PostResolveTvlsError, ResolveApiError},
    types::CallContext,
    utils::convert_map_keys_to_i32,
};

pub async fn resolve_tvls(
    call_context: Arc<CallContext>,
    body: HashMap<String, Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let body = convert_map_keys_to_i32(body).map_err(|err| {
        tracing::error!("Could not convert body keys to i32: {:?}", err);
        warp::reject::reject()
    })?;

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        let chain_resolvers = &call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ResolveApiError::Tvls(
                PostResolveTvlsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(
            chain_resolvers
                .tvls
                .resolve(addresses.into_iter().collect(), &chain_resolvers.prices),
        );
    }

    let mut tvls = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_tvls) = result.map_err(|err| {
            warp::reject::custom(ResolveApiError::Tvls(PostResolveTvlsError::Resolve(err)))
        })?;
        tvls.insert(chain_id, resolved_tvls);
    }

    Ok(warp::reply::json(&tvls))
}
