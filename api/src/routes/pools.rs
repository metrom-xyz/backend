use std::time::Duration;

use metrom_commons::types::GenericRejection;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::types::{CallContext, PoolInfo};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetPoolsQuery {
    pub amm: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    pub pools: Vec<PoolInfo>,
}

pub async fn get_pools(
    stale_measurements_limit: Duration,
    call_context: CallContext,
    query: GetPoolsQuery,
) -> Result<impl Reply, Rejection> {
    let pools = call_context
        .db
        .get_pool_infos(query.amm, stale_measurements_limit)
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch pool infos from the database: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    Ok(warp::reply::json(&Response { pools }))
}
