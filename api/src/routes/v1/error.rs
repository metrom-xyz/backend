use alloy::primitives::{Address, BigIntConversionError, B256, I256};
use metrom_commons::clients::subgraph::SubgraphQueryError;
use metrom_resolver_client::ResolveError;
use thiserror::Error;
use warp::reject::Reject;

use super::{campaigns::ProcessCampaignsError, claims::ProcessClaimsError};

use crate::{
    db::{
        campaigns::{GetCampaignByIdError, GetCampaignsError as DbGetCampaignsError},
        ReadDbError,
    },
    subgraph::{
        concentrated_liquidity_amm::{
            FetchActiveTickAndLiquidityInRangeError, FetchPoolTickError, FetchPoolTicksInRangeError,
        },
        metrom::{FetchActivitiesError, FetchCampaignIdsByOwnerError},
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
    #[error("Could not get resolved tokens")]
    NoResolvedTokens,
    #[error("Could not find the resolved token with address {0} in map")]
    NoUnpricedToken(Address),
}

#[derive(Error, Debug)]
pub enum GetCampaignsError {
    #[error("Could not fetch campaign ids owned by address {0}")]
    FetchByOwner(Address, #[source] FetchCampaignIdsByOwnerError),
    #[error("Could not fetch campaign infos for address {0} from the database")]
    ReadCampaignsByAddress(Address, #[source] DbGetCampaignsError),
    #[error("Could not fetch campaign infos from the database")]
    ReadCampaigns(#[source] DbGetCampaignsError),
    #[error("Could not process campaigns")]
    ProcessCampaigns(#[source] ProcessCampaignsError),
}

#[derive(Error, Debug)]
pub enum GetCampaignError {
    #[error("Could not fetch campaign from the database")]
    ReadCampaign(#[source] GetCampaignByIdError),
    #[error("Could not process campaign")]
    ProcessCampaigns(#[source] ProcessCampaignsError),
    #[error("Could not extract single campaign from processed vector")]
    NoCampaign,
}

#[derive(Error, Debug)]
pub enum GetClaimsError {
    #[error("Could not fetch claims from the database")]
    ReadClaims(#[source] crate::db::claims::GetClaimsError),
    #[error("Could not process claims")]
    ProcessClaims(#[source] ProcessClaimsError),
}

#[derive(Error, Debug)]
pub enum GetRewardTokensError {
    #[error("Unsupported chain")]
    UnsupportedChain,
    #[error("Could not fetch the reward tokens from the subgraph")]
    FetchRewardTokens(#[source] SubgraphQueryError),
    #[error("Could not resolve the reward tokens")]
    ResolveTokens(#[source] ResolveError),
    #[error("Missing resolved tokens")]
    MissingResolvedTokens,
    #[error("Could not fetch minimum rate for reward token with address {0}")]
    NoMinimumRate(Address),
}

#[derive(Error, Debug)]
pub enum GetFeeTokensError {
    #[error("Unsupported chain")]
    UnsupportedChain,
    #[error("Could not fetch the fee tokens from the subgraph")]
    FetchFeeTokens(#[source] SubgraphQueryError),
    #[error("Could not resolve the fee tokens")]
    ResolveTokens(#[source] ResolveError),
    #[error("Missing resolved tokens")]
    MissingResolvedTokens,
    #[error("Could not fetch minimum rate for fee token with address {0}")]
    NoMinimumRate(Address),
}

#[derive(Error, Debug)]
pub enum GetReimbursementsError {
    #[error("Could not fetch campaigns by owner from the subgraphs")]
    FetchCampaignIdsByOwner(#[source] FetchCampaignIdsByOwnerError),
    #[error("Could not fetch claims from the database")]
    ReadClaims(#[source] crate::db::claims::GetClaimsError),
    #[error("Could not process claims")]
    ProcessClaims(#[source] ProcessClaimsError),
}

#[derive(Error, Debug)]
pub enum GetPoolsError {
    #[error("Unsupported chain")]
    UnsupportedChain,
    #[error("Could not resolve pools with USD TVL")]
    Resolve(#[source] ResolveError),
}

#[derive(Error, Debug)]
pub enum GetPoolError {
    #[error("Unsupported chain")]
    UnsupportedChain,
    #[error("Could not resolve pool with USD TVL")]
    Resolve(#[source] ResolveError),
    #[error("Could not extract single pool from processed vector")]
    NoPool,
}

#[derive(Error, Debug)]
pub enum GetKpiMeasurementsError {
    #[error("Invalid time range passed: to ({0}) is less than or equal to from ({1})")]
    InvalidTimeRange(i32, i32),
    #[error("The passed time range is too large: {0} > {1}")]
    TimeRangeTooLarge(i32, i32),
    #[error("Could not convert timestamp {0} to NaiveDateTime")]
    ConvertTimestamp(i32),
    #[error("Could not fetch activity from the database")]
    ReadDb(#[source] ReadDbError),
}

#[derive(Error, Debug)]
pub enum GetLeaderboardError {
    #[error("Could not fetch leaderboard data from the database")]
    ReadDb(#[source] ReadDbError),
    #[error("Could not resolve priced reward tokens")]
    Resolve(#[source] ResolveError),
    #[error("Missing resolved tokens")]
    MissingResolvedTokens,
    #[error("No resolved token with address {0}")]
    MissingResolvedToken(Address),
}

#[derive(Error, Debug)]
pub enum GetLiquidityDensityBreakdownsError {
    #[error("Invalid surrounding ticks amount provided: {0}")]
    InvalidSurroundingTicksAmount(i32),
    #[error("Unsupported chain")]
    UnsupportedChain,
    #[error("Could not resolve pool")]
    ResolvePool(#[source] ResolveError),
    #[error("Could not get subgraph client")]
    GetSubgraphClient,
    #[error("Could not get current pool tick")]
    FetchCurrentTick(#[source] FetchPoolTickError),
    #[error("Could not get surrounding ticks")]
    GetSurroundingTicks(#[source] FetchPoolTicksInRangeError),
    #[error("Could not convert tick idx {0} from i256 to i32")]
    ConvertTickIdx(I256, #[source] BigIntConversionError),
}

#[derive(Error, Debug)]
pub enum GetLiquidityInRangeError {
    #[error("Invalid range provided ({0} > {1})")]
    InvalidRange(i32, i32),
    #[error("Unsupported chain")]
    UnsupportedChain,
    #[error("Could not resolve pool")]
    ResolvePool(#[source] ResolveError),
    #[error("Could not get subgraph client")]
    GetSubgraphClient,
    #[error("Could not fetch active tick and liquidity in range")]
    Fetch(#[source] FetchActiveTickAndLiquidityInRangeError),
}

#[derive(Error, Debug)]
pub enum GetLiquityV2CollateralsError {
    #[error("Could not resolve collaterals")]
    Resolve(#[source] ResolveError),
    #[error("Missing resolved collaterals")]
    MissingResolvedCollaterals,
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
    #[error("Could not get reimbursements for address {0}")]
    GetReimbursements(Address, #[source] GetReimbursementsError),
    #[error("Could not get pools for dex {1} in chain with id {0}")]
    GetPools(i32, String, #[source] GetPoolsError),
    #[error("Could not get pool with address {1} in chain with id {0}")]
    GetPool(i32, Address, #[source] GetPoolError),
    #[error("Could not get reward tokens in chain with id {0}")]
    GetRewardTokens(i32, #[source] GetRewardTokensError),
    #[error("Could not get fee tokens in chain with id {0}")]
    GetFeeTokens(i32, #[source] GetFeeTokensError),
    #[error("Could not get KPI measurements in chain with id {0} for campaign with id {1}")]
    GetKpiMeasurements(i32, B256, #[source] GetKpiMeasurementsError),
    #[error("Could not get leaderboard in chain with id {0} for campaign with id {1}")]
    GetLeaderboard(i32, B256, #[source] GetLeaderboardError),
    #[error(
        "Could not get liquidity density breakdown in chain with id {0} for dex {1} and pool {2}"
    )]
    GetLiquidityDensityBreakdowns(i32, Address, #[source] GetLiquidityDensityBreakdownsError),
    #[error(
        "Could not get liquidity in range in chain with id {0} for dex {1} and pool {2} (range is {3} to {4})"
    )]
    GetLiquidityInRange(i32, Address, i32, i32, #[source] GetLiquidityInRangeError),
    #[error("Could not get Liquity v2 collaterals in chain with id {0} for brand {1}")]
    GetLiquityV2Collaterals(i32, String, #[source] GetLiquityV2CollateralsError),
}

impl Reject for ApiError {}
