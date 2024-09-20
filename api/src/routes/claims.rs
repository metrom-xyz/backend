use metrom_commons::types::Address;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    error::ApiError,
    types::{CallContext, ClaimInfo},
};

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
        .map_err(|err| warp::reject::custom(ApiError::GetClaims(query.address, err)))?;

    Ok(warp::reply::json(&Response { claims }))
}
