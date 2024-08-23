use metrom_commons::types::{BigDecimal, BigUint, GenericRejection};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::types::{CallContext, PoolInfo};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolsQuery {
    pub chain_id: BigUint,
    pub amm: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    pub pools: Vec<PoolInfo>,
}

pub async fn get_pools(
    min_tvl_usd: BigDecimal,
    call_context: CallContext,
    query: GetPoolsQuery,
) -> Result<impl Reply, Rejection> {
    let pools = call_context
        .db
        .get_pool_infos(
            query.chain_id,
            query.amm,
            call_context.stale_measurements_limit,
            min_tvl_usd,
        )
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch pool infos from the database: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    Ok(warp::reply::json(&Response { pools }))
}
