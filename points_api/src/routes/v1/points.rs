use std::{collections::HashMap, sync::Arc};

use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::DateTime;
use metrom_commons::{http::ApiError, types::address::Address};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    db::{Leaderboard, PointsBreakdown},
    types::{AppState, BrandCtx},
};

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
    State(state): State<Arc<AppState>>,
    brand: BrandCtx,
    Path(user): Path<Address>,
) -> Result<Json<UserPointsResponse>, ApiError> {
    let breakdown = state
        .db
        .get_user_distribution_breakdown(brand.slug.clone(), user)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not get points breakdown for brand {} and user {user}",
                brand.slug
            ),
            cause: Some(cause),
        })?;

    let total = breakdown
        .iter()
        .fold(0.0, |total, item| total + item.amount);

    Ok(Json(UserPointsResponse { breakdown, total }))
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
    State(state): State<Arc<AppState>>,
    brand: BrandCtx,
    Query(query): Query<GetCampaignPointsQuery>,
) -> Result<Json<CampaignPointsResponse>, ApiError> {
    let mut ids = vec![];
    for id in query.ids.split(",") {
        ids.push(id.parse::<i32>().map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not parse {id} to i32"),
            cause: Some(cause.into()),
        })?);
    }

    let distributions = state
        .db
        .get_campaign_distributions(brand.slug.clone(), &ids)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not get distributions list for campaign with ids {ids:?} on brand {}",
                brand.slug
            ),
            cause: Some(cause),
        })?;

    Ok(Json(CampaignPointsResponse { distributions }))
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
    State(state): State<Arc<AppState>>,
    brand: BrandCtx,
    Query(query): Query<GetLeaderboardQuery>,
) -> Result<Json<Leaderboard>, ApiError> {
    let response = state
        .db
        .get_points_leaderboard(brand.slug.clone(), query.page, query.page_size, query.account)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not get points leaderboard for brand {} at page {} with size {} and with specific account {:?}",
                brand.slug, query.page, query.page_size, query.account
            ),
            cause: Some(cause),
        })?;

    Ok(Json(response))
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
    State(state): State<Arc<AppState>>,
    brand: BrandCtx,
    Query(query): Query<GetDistributionsInRangeQuery>,
) -> Result<Json<HashMap<Address, f64>>, ApiError> {
    let from = DateTime::from_timestamp(query.from as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Invalid from timestamp {}", query.from),
            cause: None,
        })?
        .naive_utc();

    let to = DateTime::from_timestamp(query.to as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Invalid to timestamp {}", query.to),
            cause: None,
        })?
        .naive_utc();

    if to <= from {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "Invalid time range specified".into(),
            cause: None,
        });
    }

    let response = state
        .db
        .get_distributions_in_range(brand.slug.clone(), from, to, query.chain_id)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not get distributed points for brand {} in time range {from} to {to} for chain with id {:?}",
                brand.slug, query.chain_id
            ),
            cause: Some(cause),
        })?;

    Ok(Json(response))
}
