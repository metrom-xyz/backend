use metrom_commons::BigUint;
use serde::Deserialize;
use warp::{Rejection, Reply};

use crate::db::MetromDb;

#[derive(Deserialize)]
pub struct GetClaimsQuery {
    pub page: usize,
    pub page_size: usize,
}

pub async fn get_claims<D: MetromDb>(
    chain_id: BigUint,
    query: GetClaimsQuery,
    db: D,
) -> Result<Box<dyn Reply>, Rejection> {
    Ok(Box::new(warp::reply::reply()))
}
