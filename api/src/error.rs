use std::convert::Infallible;

use alloy::primitives::{Address, B256};
use metrom_commons::clients::subgraph::SubgraphQueryError;
use metrom_resolver_client::ResolveError;
use serde::Serialize;
use thiserror::Error;
use warp::{
    http::StatusCode,
    reject::{Reject, Rejection},
    reply::Reply,
};

use crate::{
    db::{campaigns::GetCampaignByIdError, ReadDbError},
    routes::{campaigns::ProcessCampaignsError, claims::ProcessClaimsError},
    subgraph::metrom::{
        FetchActivitiesError, FetchCampaignIdsByOwnerError, FetchWhitelistedRewardTokensError,
    },
};

#[derive(Error, Debug)]
pub enum GetActivitiesError {
    #[error("Could not find Metrom subgraph client")]
    SubgraphClient,
    #[error("Invalid time range passed: to ({0}) is less than or equal to from ({1})")]
    InvalidTimeRange(i32, i32),
    #[error("The passed time range is too large: {0} > {1}")]
    TimeRangeTooLarge(i32, i32),
    #[error("Could not convert timestamp {0} to NaiveDateTime")]
    ConvertTimestamp(i32),
    #[error("Could not fetch activity from subgraph")]
    FetchActivities(#[source] FetchActivitiesError),
    #[error("Could not resolve tokens")]
    ResolveTokens(#[source] ResolveError),
    #[error("Missing resolved tokens")]
    MissingResolvedTokens,
    #[error("Could not find the resolved token with address {0} in map")]
    NoUnpricedToken(Address),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum GetCampaignsError {
    #[error("Could not fetch campaign ids owned by address {0}")]
    FetchByOwner(Address, #[source] FetchCampaignIdsByOwnerError),
    #[error("Could not fetch campaign infos for address {0} from the database")]
    ReadCampaignsByAddress(Address, #[source] ReadDbError),
    #[error("Could not fetch campaign infos from the database")]
    ReadCampaigns(#[source] ReadDbError),
    #[error("Could not process campaigns")]
    ProcessCampaigns(#[source] ProcessCampaignsError),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum GetCampaignError {
    #[error("Could not fetch campaign from the database")]
    ReadCampaign(#[source] GetCampaignByIdError),
    #[error("Could not process campaign")]
    ProcessCampaigns(#[source] ProcessCampaignsError),
    #[error("Could not extract single campaign from processed vector")]
    NoCampaign,
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum GetClaimsError {
    #[error("Could not fetch claims from the database")]
    ReadClaims(#[source] crate::db::claims::GetClaimsError),
    #[error("Could not process claims")]
    ProcessClaims(#[source] ProcessClaimsError),
}

#[derive(Error, Debug)]
pub enum GetWhitelistedRewardTokensError {
    #[error("Could not find Metrom subgraph client")]
    SubgraphClient,
    #[error("Could not fetch the whitelisted reward tokens from the subgraph")]
    FetchWhitelistedRewardTokens(#[source] FetchWhitelistedRewardTokensError),
    #[error("Could not resolve the whitelisted reward tokens")]
    ResolveTokens(#[source] ResolveError),
    #[error("Missing resolved tokens")]
    MissingResolvedTokens,
    #[error("Missing USD price for resolved token at address {0}")]
    NoUsdPrice(Address),
    #[error("Could not fetch minimum rate for whitelisted reward token with address {0}")]
    NoMinimumRate(Address),
}

#[derive(Error, Debug)]
pub enum GetPoolsError {
    #[error("Could not fetch pool addresses")]
    FetchAddresses(#[source] SubgraphQueryError),
    #[error("Could not resolve pools")]
    Resolve(#[source] ResolveError),
    #[error("Missing resolved pools")]
    MissingResolvedPools,
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum GetReimboursementsError {
    #[error("Could not fetch campaigns by owner from the subgraphs")]
    FetchCampaignIdsByOwner(#[source] FetchCampaignIdsByOwnerError),
    #[error("Could not fetch claims from the database")]
    ReadClaims(#[source] crate::db::claims::GetClaimsError),
    #[error("Could not process claims")]
    ProcessClaims(#[source] ProcessClaimsError),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ApiError {
    #[error("Could not get activity for address {0} on chain id {1}")]
    GetActivities(Address, i32, #[source] GetActivitiesError),
    #[error("Could not get campaigns")]
    GetCampaigns(#[source] GetCampaignsError),
    #[error("Could not get campaign with id {0} in chain with id {1}")]
    GetCampaign(B256, i32, #[source] GetCampaignError),
    #[error("Could not get claims")]
    GetClaims(#[source] GetClaimsError),
    #[error("Could not get reimboursements for address {0}")]
    GetReimboursements(Address, #[source] GetReimboursementsError),
    #[error("Could not get pools for AMM {1} in chain with id {0}")]
    GetPools(i32, String, #[source] GetPoolsError),
    #[error("Could not get whitelisted reward tokens in chain with id {0}")]
    GetWhitelistedRewardTokens(i32, #[source] GetWhitelistedRewardTokensError),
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
        tracing::error!("An error occurred while processing a request: {err:?}");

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
