use std::sync::Arc;

use alloy::primitives::Address;
use metrom_resolver_client::PoolToken;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{routes::v1::error::ApiError, types::CallContext};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolWithTvlAndAddress {
    pub address: Address,
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub usd_tvl: f64,
    pub fee: Option<f64>,
}

/// Gets valid campaign target pools.
///
/// Given a chain id and an AMM, gets all the valid pools on which a Metrom
/// campaign can be created on in that chain and on that AMM.
#[utoipa::path(
    get,
    path = "/pools/{chainId}/{amm}",
    tag = "Pools",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("amm" = String, Path, description = "The id of the targeted AMM.")
    ),
    responses(
        (status = 200, description = "A full list of pools on which a Metrom campaign can be created in the targeted chain for the targeted AMM.")
    )
)]
pub async fn get_pools(
    call_context: Arc<CallContext>,
    chain_id: i32,
    amm: String,
    minimum_usd_tvl: f64,
) -> Result<impl Reply, Rejection> {
    let pools = call_context
        .resolver
        .get_pools_with_usd_tvl(chain_id, amm.clone())
        .await
        .map_err(|err| warp::reject::custom(ApiError::GetPools(chain_id, amm, err)))?;

    let mut valid_pools = vec![];
    for (address, resolved_pool) in pools.into_iter() {
        if resolved_pool.usd_tvl >= minimum_usd_tvl {
            valid_pools.push(PoolWithTvlAndAddress {
                address,
                amm: resolved_pool.amm,
                token0: resolved_pool.token0,
                token1: resolved_pool.token1,
                fee: resolved_pool.fee,
                usd_tvl: resolved_pool.usd_tvl,
            })
        }
    }

    valid_pools.sort_by(|a, b| b.usd_tvl.partial_cmp(&a.usd_tvl).unwrap());

    Ok(warp::reply::json(&valid_pools))
}
