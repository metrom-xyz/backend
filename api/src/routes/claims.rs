use metrom_commons::types::{Address, GenericRejection};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::types::{CallContext, ClaimInfo};

#[derive(Deserialize)]
pub struct GetClaimsQuery {
    pub address: Address,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub claims: Vec<ClaimInfo>,
}

pub async fn get_claims(
    call_context: CallContext,
    query: GetClaimsQuery,
) -> Result<impl Reply, Rejection> {
    let claims = call_context
        .db
        .get_claim_infos(&query.address)
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch claims data from the database: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    Ok(warp::reply::json(&Response { claims }))
}
