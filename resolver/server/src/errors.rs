use std::convert::Infallible;

use metrom_commons::clients::subgraph::SubgraphQueryError;
use serde::Serialize;
use thiserror::Error;
use warp::{
    http::StatusCode,
    reject::{Reject, Rejection},
    reply::Reply,
};

use crate::resolvers::{
    pools::ResolvePoolsError, prices::ResolvePricesError, tokens::ResolveTokensError,
    tvls::ResolveTvlsError,
};

#[derive(Error, Debug)]
pub enum PostResolveTokensError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve tokens")]
    Resolve(#[source] ResolveTokensError),
    #[error("Could not resolve token prices")]
    ResolvePrices(#[source] ResolvePricesError),
    #[error("Could not get tokens in chain with id {0} from resolved map")]
    MissingChainId(i32),
}

#[derive(Error, Debug)]
pub enum PostResolvePoolsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve pools")]
    Resolve(#[source] ResolvePoolsError),
    #[error("Could not resolve pool TVLs")]
    ResolveTvls(#[source] ResolveTvlsError),
    #[error("Could not get pools in chain with id {0} from resolved map")]
    MissingChainId(i32),
}

#[derive(Error, Debug)]
pub enum PostResolvePricesError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve prices")]
    Resolve(#[source] ResolvePricesError),
}

#[derive(Error, Debug)]
pub enum PostResolveTvlsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve TVLs")]
    Resolve(#[source] ResolveTvlsError),
}

#[derive(Error, Debug)]
pub enum GetAllPoolsWithTvlsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("AMM {0} is not supported")]
    UnsupportedAmm(String),
    #[error("Could not fetch pool addresses")]
    FetchPoolAddresses(#[source] SubgraphQueryError),
    #[error("Could not resolve pools")]
    ResolvePools(#[source] ResolvePoolsError),
    #[error("Could not resolve TVLs")]
    ResolveTvls(#[source] ResolveTvlsError),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ApiError {
    #[error("Could not resolve tokens")]
    ResolveTokens(#[source] PostResolveTokensError),
    #[error("Could not resolve pools")]
    ResolvePools(#[source] PostResolvePoolsError),
    #[error("Could not resolve prices")]
    ResolvePrices(#[source] PostResolvePricesError),
    #[error("Could not resolve TVLs")]
    ResolveTvls(#[source] PostResolveTvlsError),
    #[error("Could not resolve TVLs")]
    GetAllPoolsWithTvls(#[source] GetAllPoolsWithTvlsError),
}

impl Reject for ApiError {}

#[derive(Serialize)]
pub struct ErrorResponse {
    pub code: u16,
    pub msg: String,
}

pub async fn handle_rejection(rejection: Rejection) -> Result<impl Reply, Infallible> {
    let code;

    let response: ErrorResponse = if rejection.is_not_found() {
        code = StatusCode::NOT_FOUND;
        ErrorResponse {
            code: code.as_u16(),
            msg: "Not found".into(),
        }
    } else if let Some(err) = rejection.find::<ApiError>() {
        tracing::error!("An error occurred while processing a resolve request: {err:?}");

        code = StatusCode::INTERNAL_SERVER_ERROR;
        ErrorResponse {
            code: code.as_u16(),
            msg: err.to_string(),
        }
    } else {
        tracing::error!("Unhandled rejection: {rejection:?}");
        code = StatusCode::INTERNAL_SERVER_ERROR;
        ErrorResponse {
            code: code.as_u16(),
            msg: "Unhandled internal server error".into(),
        }
    };

    Ok(warp::reply::with_status(warp::reply::json(&response), code))
}
