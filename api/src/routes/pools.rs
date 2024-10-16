use std::sync::Arc;

use alloy::primitives::Address;
use metrom_resolver_client::PoolToken;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{error::ApiError, types::CallContext};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub chain_id: i32,
    pub amm: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolWithAddressAndTvl {
    pub address: Address,
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub fee: Option<f64>,
    pub usd_tvl: f64,
}

pub async fn get_pools(
    call_context: Arc<CallContext>,
    minimum_usd_tvl: f64,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let pools = call_context
        .resolver
        .get_pools_with_usd_tvl(query.chain_id, query.amm.clone())
        .await
        .map_err(|err| warp::reject::custom(ApiError::GetPools(query.chain_id, query.amm, err)))?;

    let mut valid_pools = vec![];
    for (address, resolved_pool) in pools.into_iter() {
        if resolved_pool
            .usd_tvl
            .map(|tvl| tvl < minimum_usd_tvl)
            .unwrap_or(true)
        {
            continue;
        }

        valid_pools.push(PoolWithAddressAndTvl {
            address,
            amm: resolved_pool.amm,
            token0: resolved_pool.token0,
            token1: resolved_pool.token1,
            fee: resolved_pool.fee,
            usd_tvl: resolved_pool.usd_tvl.unwrap(),
        })
    }

    Ok(warp::reply::json(&valid_pools))
}
