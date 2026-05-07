use std::sync::Arc;

use axum::{Json, extract::State};
use chrono::Utc;
use metrom_commons::{http::ApiError, types::address::Address};
use metrom_points_commons::LiquidityLandPosition;
use reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;

use crate::types::AppState;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountsResponse {
    pub accounts: Vec<Address>,
}

/// Gets Liquidity Land boosted accounts.
///
/// Gets a list of users enjoying a boost in points earned coming from Liquidity Land.
#[utoipa::path(
    get,
    path = "/liquidity-land/users",
    tag = "Liquidity Land",
    responses(
        (status = 200, description = "The accounts that are boosted through Liquidity Land.", body = AccountsResponse)
    )
)]
pub async fn get_accounts(
    State(state): State<Arc<AppState>>,
) -> Result<Json<AccountsResponse>, ApiError> {
    let Some(liquidity_land_endpoint) = state.liquidity_land_endpoint.clone() else {
        return Ok(Json(AccountsResponse { accounts: vec![] }));
    };

    let response = reqwest::get(liquidity_land_endpoint.clone())
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not fetch Liquidity Land positions from endpoint {liquidity_land_endpoint}"
            ),
            cause: Some(cause.into()),
        })?;

    let response: Vec<LiquidityLandPosition> =
        response.json().await.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not deserialize Liquidity Land positions from endpoint {liquidity_land_endpoint}"
            ),
            cause: Some(cause.into()),
        })?;

    let now = Utc::now();
    let mut accounts = vec![];
    for position in response.into_iter() {
        if position.date <= now {
            let address = match position.wallet_address.parse::<Address>() {
                Ok(address) => address,
                Err(_) => continue,
            };
            accounts.push(address);
        }
    }

    Ok(Json(AccountsResponse { accounts }))
}
