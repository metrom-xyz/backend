use thiserror::Error;
use warp::reject::Reject;

use crate::resolvers::{
    pools::{ResolveAllPoolsWithUsdTvlError, ResolvePoolsError},
    prices::ResolvePricesError,
    tokens::ResolveTokensError,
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
    #[error("Could not resolve all pools with USD TVL")]
    Resolve(#[source] ResolveAllPoolsWithUsdTvlError),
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
