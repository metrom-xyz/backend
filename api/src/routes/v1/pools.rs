use std::sync::Arc;

use warp::{Rejection, Reply};

use crate::{
    routes::v1::error::ApiError,
    types::{AmmPoolWithTvlAndAddress, CallContext},
};

use super::error::GetPoolsError;

/// Gets valid campaign target pools.
///
/// Given a chain id and an AMM, gets all the valid pools on which a Metrom
/// campaign can be created on in that chain and on that AMM.
#[utoipa::path(
    get,
    path = "/pools/{chainId}/{dex}",
    tag = "Pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("dex" = String, Path, description = "The id of the targeted dex.")
    ),
    responses(
        (
            status = 200,
            description = "A full list of AMM pools on which a Metrom campaign can be created in the targeted chain for the targeted AMM.",
            body = Vec<AmmPoolWithTvlAndAddress>
        )
    )
)]
pub async fn get_pools(
    call_context: Arc<CallContext>,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let minimum_usd_tvl = call_context
        .chain_context
        .get(&chain_id)
        .ok_or(warp::reject::custom(ApiError::GetPools(
            chain_id,
            dex.clone(),
            GetPoolsError::UnsupportedChain,
        )))?
        .pools_minimum_usd_tvl;

    let pools = call_context
        .resolver
        .get_amm_pools_with_usd_tvl(chain_id, dex.clone())
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetPools(
                chain_id,
                dex,
                GetPoolsError::Resolve(err),
            ))
        })?;

    let mut valid_pools: Vec<AmmPoolWithTvlAndAddress> = vec![];
    for resolved_pool_with_address in pools.into_iter() {
        if resolved_pool_with_address.1.usd_tvl >= minimum_usd_tvl {
            valid_pools.push(resolved_pool_with_address.into())
        }
    }

    valid_pools.sort_by(|a, b| b.usd_tvl.partial_cmp(&a.usd_tvl).unwrap());

    Ok(warp::reply::json(&valid_pools))
}
