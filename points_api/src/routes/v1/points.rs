use std::{collections::HashMap, sync::Arc};

use chrono::DateTime;
use metrom_commons::{api_error, types::address::Address, unwrap_or_api_error};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::db::{Db, Leaderboard, PointsBreakdown};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UserPointsResponse {
    pub breakdown: Vec<PointsBreakdown>,
    pub total: f64,
}

/// Gets a points breakdown.
///
/// Gets a points breakdown for a user.
#[utoipa::path(
    get,
    path = "/points/users/{user}",
    tag = "Points",
    params(
        ("user" = Address, Path, description = "The address of the user for which to fetch the points amount."),
    ),
    responses(
        (status = 200, description = "The amount of points the user has accrued along with a sources breakdown.", body = UserPointsResponse)
    )
)]
pub async fn get_user_points(
    db: Arc<Db>,
    brand: String,
    user: Address,
) -> Result<impl Reply, Rejection> {
    let breakdown = unwrap_or_api_error!(
        db.get_user_distribution_breakdown(brand.clone(), user)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not get points breakdown for brand {brand} and user {user}"
    );

    let total = breakdown
        .iter()
        .fold(0.0, |total, item| total + item.amount);

    Ok(warp::reply::json(&UserPointsResponse { breakdown, total }))
}

#[derive(Serialize, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetCampaignPointsQuery {
    /// The ids of the campaign for which to fetch the points list, separated by a comma.
    pub ids: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignPointsResponse {
    pub distributions: HashMap<Address, f64>,
}

/// Gets a list of distributed points for a given campaigns.
///
/// Gets a list of distributed points for a given campaigns.
#[utoipa::path(
    get,
    path = "/points/campaigns",
    tag = "Points",
    params(GetCampaignPointsQuery),
    responses(
        (status = 200, description = "The list of users that accrued points for the given campaign, along with the accrued points.", body = CampaignPointsResponse)
    )
)]
pub async fn get_campaign_distributions(
    db: Arc<Db>,
    brand: String,
    query: GetCampaignPointsQuery,
) -> Result<impl Reply, Rejection> {
    let mut ids = vec![];
    for id in query.ids.split(",") {
        ids.push(unwrap_or_api_error!(
            id.parse::<i32>(),
            StatusCode::BAD_REQUEST,
            "Could not parse {} to i32",
            id
        ));
    }

    let distributions = unwrap_or_api_error!(
        db.get_campaign_distributions(brand.clone(), &ids).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not get distributions list for campaign with ids {:?} on brand {}",
        ids,
        brand
    );

    Ok(warp::reply::json(&CampaignPointsResponse { distributions }))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetLeaderboardQuery {
    /// The page index.
    pub page: usize,
    /// The page size.
    pub page_size: usize,
    /// Optionally enables fetching the leaderboard's position for a specific account.
    pub account: Option<Address>,
}

/// Paginated leaderboard.
///
/// Gets a paginated points leaderboard.
#[utoipa::path(
    get,
    path = "/points/leaderboard",
    tag = "Points",
    params(GetLeaderboardQuery),
    responses(
        (status = 200, description = "The leaderboard.", body = Leaderboard)
    )
)]
pub async fn get_leaderboard(
    db: Arc<Db>,
    brand: String,
    query: GetLeaderboardQuery,
) -> Result<impl Reply, Rejection> {
    let response = unwrap_or_api_error!(
        db.get_points_leaderboard(brand.clone(), query.page, query.page_size, query.account)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not get points leaderboard for brand {} at page {} with size {} and with specific account {:?}",
        brand,
        query.page,
        query.page_size,
        query.account
    );

    Ok(warp::reply::json(&response))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetDistributionsInRangeQuery {
    /// The lower bound of the time range (UNIX epoch format).
    pub from: u64,
    /// The upper bound of the time range (UNIX epoch format).
    pub to: u64,
    /// The chain id.
    pub chain_id: Option<i32>,
}

/// Points distributed in time range.
///
/// Gets a map of accounts to distributed points over a given time range and optional filters.
#[utoipa::path(
    get,
    path = "/points/distributions-in-range",
    tag = "Points",
    params(GetDistributionsInRangeQuery),
    responses(
        (status = 200, description = "The aggregate distributions in the specified time range.", body = HashMap<Address, f64>)
    )
)]
pub async fn get_distributions_in_range(
    db: Arc<Db>,
    brand: String,
    query: GetDistributionsInRangeQuery,
) -> Result<impl Reply, Rejection> {
    let from = unwrap_or_api_error!(
        DateTime::from_timestamp(query.from as i64, 0),
        StatusCode::BAD_REQUEST,
        "Invalid from timestamp {}",
        query.from
    )
    .naive_utc();

    let to = unwrap_or_api_error!(
        DateTime::from_timestamp(query.to as i64, 0),
        StatusCode::BAD_REQUEST,
        "Invalid from timestamp {}",
        query.from
    )
    .naive_utc();

    if to <= from {
        api_error!(StatusCode::BAD_REQUEST, "Invalid time range specified");
    }

    let response = unwrap_or_api_error!(
        db.get_distributions_in_range(brand.clone(), from, to, query.chain_id)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not get distributed points for brand {} in time range {} to {} for chain with id {:?}",
        brand,
        from,
        to,
        query.chain_id
    );

    Ok(warp::reply::json(&response))
}
