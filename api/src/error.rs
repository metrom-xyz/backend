use std::convert::Infallible;

use metrom_commons::types::{Address, BigUint, BigUintFromI32Error, Bytes32};
use serde::Serialize;
use thiserror::Error;
use warp::{
    http::StatusCode,
    reject::{Reject, Rejection},
    reply::Reply,
};

use crate::{
    db::{
        GetCampaignInfoError, GetCampaignInfosError, GetClaimInfosError, GetPoolInfosError,
        GetPricedTokenInfosError, GetReimboursementInfosError, GetUnpricedTokenInfosError,
    },
    routes::campaigns::ProcessRawCampaignError,
    subgraph::{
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
    #[error("Could not convert timestamp to BigUint")]
    ConvertTimestamp(#[source] BigUintFromI32Error),
    #[error("Could not fetch activity from subgraph")]
    FetchActivities(#[source] FetchActivitiesError),
    #[error("Could not fetch unpriced token info from database")]
    GetUnpricedTokenInfo(#[source] GetUnpricedTokenInfosError),
    #[error("Could not find unpriced token info in map")]
    NoUnpricedTokenInfo,
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum GetCampaignsError {
    #[error("Could not fetch campaign ids owned by address {0}")]
    FetchByOwner(Address, #[source] FetchCampaignIdsByOwnerError),
    #[error("Could not fetch campaign infos for address {0} from the database")]
    FetchCampaignInfosByAddress(Address, #[source] GetCampaignInfosError),
    #[error("Could not fetch campaign infos from the database")]
    FetchCampaignInfos(#[source] GetCampaignInfosError),
    #[error("Could not process raw campaign")]
    ProcessRawCampaign(#[source] ProcessRawCampaignError),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum GetCampaignError {
    #[error("Could not fetch campaign info from the database")]
    FetchCampaignInfo(#[source] GetCampaignInfoError),
    #[error("Could not process raw campaign")]
    ProcessRawCampaign(#[source] ProcessRawCampaignError),
}

#[derive(Error, Debug)]
pub enum GetWhitelistedRewardTokensError {
    #[error("Could not find Metrom subgraph client")]
    SubgraphClient,
    #[error("Could not fetch the whitelisted reward tokens from the subgraph")]
    FetchWhitelistedRewardTokens(#[source] FetchWhitelistedRewardTokensError),
    #[error("Could not fetch priced token infos from the database")]
    GetPricedTokenInfos(#[source] GetPricedTokenInfosError),
    #[error("Could not fetch minimum rate for whitelisted reward token with address {0}")]
    NoMinimumRate(Address),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum GetReimboursementsError {
    #[error("Could not fetch campaign ids for owner")]
    FetchCampaignsByOwner(#[source] FetchCampaignIdsByOwnerError),
    #[error("Could not fetch reimboursements info from the database")]
    FetchReimboursementInfos(#[source] GetReimboursementInfosError),
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ApiError {
    #[error("Could not get activity for address {0} on chain id {1}")]
    GetActivities(Address, BigUint, #[source] GetActivitiesError),
    #[error("Could not get campaigns")]
    GetCampaigns(#[source] GetCampaignsError),
    #[error("Could not get campaign with id {0} in chain with id {1}")]
    GetCampaign(Bytes32, BigUint, #[source] GetCampaignError),
    #[error(
        "Could not get claims for address {0} in chain with id {1:?} with AMM {2:?} and in pool {3:?}"
    )]
    GetClaims(
        Address,
        Option<BigUint>,
        Option<String>,
        Option<Address>,
        #[source] GetClaimInfosError,
    ),
    #[error("Could not get reimboursements for address {0}")]
    GetReimboursements(Address, #[source] GetReimboursementsError),
    #[error("Could not get pools for AMM {0} in chain with id {1}")]
    GetPools(String, BigUint, #[source] GetPoolInfosError),
    #[error("Could not get whitelisted reward tokens in chain with id {0}")]
    GetWhitelistedRewardTokens(BigUint, #[source] GetWhitelistedRewardTokensError),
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
