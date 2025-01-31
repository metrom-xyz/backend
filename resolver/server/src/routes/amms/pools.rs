use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, GetAllPoolsWithTvlsError, PostResolveAmmPoolsError},
    types::CallContext,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveQuery {
    with_usd_tvls: Option<bool>,
}

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: ResolveQuery,
    body: HashMap<i32, Vec<Address>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, addresses) in body.into_iter() {
        let chain_resolvers = &call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ApiError::ResolveAmmPools(
                PostResolveAmmPoolsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(chain_resolvers.amms.resolve_pools(
            addresses.into_iter().collect(),
            &chain_resolvers.prices,
            query.with_usd_tvls.unwrap_or(false),
        ));
    }

    let mut pools = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_pools) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolveAmmPools(
                PostResolveAmmPoolsError::Resolve(err),
            ))
        })?;
        pools.insert(chain_id, resolved_pools);
    }

    Ok(warp::reply::json(&pools))
}

pub async fn get_all_with_usd_tvls(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let chain_context =
        call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ApiError::GetAllPoolsWithTvls(
                GetAllPoolsWithTvlsError::UnsupportedChain(chain_id),
            )))?;

    Ok(warp::reply::json(
        &chain_context
            .resolvers
            .amms
            .resolve_all_pools_with_usd_tvl(dex, &chain_context.resolvers.prices)
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetAllPoolsWithTvls(
                    GetAllPoolsWithTvlsError::Resolve(err),
                ))
            })?,
    ))
}
