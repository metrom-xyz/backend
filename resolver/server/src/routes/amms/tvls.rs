use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_commons::convert_map_keys_to_i32;
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, PostResolveAmmPoolTvlsError},
    types::CallContext,
};

pub async fn resolve(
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
            .ok_or(warp::reject::custom(ApiError::ResolveAmmPoolTvls(
                PostResolveAmmPoolTvlsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(
            chain_resolvers
                .amms
                .tvls
                .resolve(addresses.into_iter().collect(), &chain_resolvers.prices),
        );
    }

    let mut tvls = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_tvls) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolveAmmPoolTvls(
                PostResolveAmmPoolTvlsError::Resolve(err),
            ))
        })?;
        tvls.insert(chain_id, resolved_tvls);
    }

    Ok(warp::reply::json(&tvls))
}
