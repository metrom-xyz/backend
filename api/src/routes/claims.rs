use metrom_commons::types::{Address, BigUint};
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::{error::ApiError, types::CallContext};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetClaimsQuery {
    pub user: Address,
    pub chain_id: Option<BigUint>,
    pub amm: Option<String>,
    pub pool: Option<Address>,
}

pub async fn get_claims(
    call_context: CallContext,
    query: GetClaimsQuery,
) -> Result<impl Reply, Rejection> {
    let claims = call_context
        .db
        .get_claim_infos(
            query.user,
            query.chain_id.as_ref(),
            query.amm.as_ref(),
            query.pool.as_ref(),
        )
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetClaims(
                query.user,
                query.chain_id,
                query.amm,
                query.pool,
                err,
            ))
        })?;

    Ok(warp::reply::json(&claims))
}
