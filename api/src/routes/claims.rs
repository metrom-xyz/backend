use metrom_commons::types::Address;
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{error::ApiError, types::CallContext};

#[derive(Deserialize)]
pub struct GetClaimsQuery {
    pub address: Address,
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

    Ok(warp::reply::json(&claims))
}
