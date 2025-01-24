use thiserror::Error;
use warp::reject::Reject;

use crate::{
    resolvers::{
        amms::{
            pools::{ResolveAllAmmPoolsWithUsdTvlError, ResolveAmmPoolsError},
            tvls::ResolveAmmPoolTvlsError,
        },
        liquity_v2::collaterals::ResolveLiquityV2CollateralsError,
        prices::ResolvePricesError,
        tokens::ResolveTokensError,
    },
    subgraph::liquity_v2::LiquityV2SubgraphClientError,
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
pub enum PostResolveAmmPoolsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve AMM pools")]
    Resolve(#[source] ResolveAmmPoolsError),
    #[error("Could not resolve AMM pool TVLs")]
    ResolveTvls(#[source] ResolveAmmPoolTvlsError),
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
pub enum PostResolveAmmPoolTvlsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve AMM pool TVLs")]
    Resolve(#[source] ResolveAmmPoolTvlsError),
}

#[derive(Error, Debug)]
pub enum GetAllPoolsWithTvlsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve all pools with USD TVL")]
    Resolve(#[source] ResolveAllAmmPoolsWithUsdTvlError),
}

#[derive(Error, Debug)]
pub enum PostResolveLiquityV2DebtsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve AMM pool TVLs")]
    Resolve(#[source] LiquityV2SubgraphClientError),
}

#[derive(Error, Debug)]
pub enum PostResolveLiquityV2CollateralsError {
    #[error("Chain with id {0} is not supported")]
    UnsupportedChain(i32),
    #[error("Could not resolve AMM pool TVLs")]
    Resolve(#[source] ResolveLiquityV2CollateralsError),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ApiError {
    #[error("Could not resolve tokens")]
    ResolveTokens(#[source] PostResolveTokensError),
    #[error("Could not resolve AMM pools")]
    ResolveAmmPools(#[source] PostResolveAmmPoolsError),
    #[error("Could not resolve prices")]
    ResolvePrices(#[source] PostResolvePricesError),
    #[error("Could not resolve AMM pool TVLs")]
    ResolveAmmPoolTvls(#[source] PostResolveAmmPoolTvlsError),
    #[error("Could not get all AMM pool with TVLs")]
    GetAllPoolsWithTvls(#[source] GetAllPoolsWithTvlsError),
    #[error("Could not resolve Liquity v2 debts")]
    ResolveLiquityV2Debts(#[source] PostResolveLiquityV2DebtsError),
    #[error("Could not resolve Liquity v2 debts")]
    ResolveLiquityV2Collaterals(#[source] PostResolveLiquityV2CollateralsError),
}

impl Reject for ApiError {}
