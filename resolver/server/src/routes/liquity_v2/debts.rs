use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_commons::convert_map_keys_to_i32;
use warp::{Rejection, Reply};

use crate::{
    errors::{ApiError, PostResolveLiquityV2DebtsError},
    types::CallContext,
};

// TODO: investigate how to add correct caching
pub async fn resolve(
    call_context: Arc<CallContext>,
    body: HashMap<String, HashMap<String, Vec<Address>>>,
) -> Result<impl Reply, Rejection> {
    let body = convert_map_keys_to_i32(body).map_err(|err| {
        tracing::error!("Could not convert body keys to i32: {:?}", err);
        warp::reject::reject()
    })?;

    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_id, brands_and_collaterals) in body.into_iter() {
        let chain_resolvers = &call_context
            .get(&chain_id)
            .ok_or(warp::reject::custom(ApiError::ResolveLiquityV2Debts(
                PostResolveLiquityV2DebtsError::UnsupportedChain(chain_id),
            )))?
            .resolvers;

        futures.push(
            chain_resolvers
                .liquity_v2s
                .debts
                .resolve(brands_and_collaterals),
        );
    }

    let mut debts: HashMap<i32, HashMap<String, f64>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, resolved_debts) = result.map_err(|err| {
            warp::reject::custom(ApiError::ResolveLiquityV2Debts(
                PostResolveLiquityV2DebtsError::Resolve(err),
            ))
        })?;
        debts
            .entry(chain_id)
            .or_default()
            .extend(resolved_debts.into_iter());
    }

    Ok(warp::reply::json(&debts))
}
