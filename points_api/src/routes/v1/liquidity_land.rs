use std::sync::Arc;

use chrono::Utc;
use metrom_commons::{types::address::Address, unwrap_or_api_error};
use metrom_points_commons::LiquidityLandPosition;
use reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::db::Db;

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
    _db: Arc<Db>,
    _brand: String,
    liquidity_land_endpoint: Option<String>,
) -> Result<impl Reply, Rejection> {
    if let Some(liquidity_land_endpoint) = liquidity_land_endpoint {
        let response = unwrap_or_api_error!(
            reqwest::get(liquidity_land_endpoint.clone()).await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not fetch Liquidity Land positions from endpoint {}",
            liquidity_land_endpoint
        );

        let response: Vec<LiquidityLandPosition> = unwrap_or_api_error!(
            response.json().await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not deserialize Liquidity Land positions from endpoint {}",
            liquidity_land_endpoint
        );

        let now = Utc::now();
        let mut accounts = vec![];
        for position in response.into_iter() {
            if position.date <= now {
                let address = match position.wallet_address.parse::<Address>() {
                    Ok(address) => address,
                    Err(_) => {
                        continue;
                    }
                };
                accounts.push(address);
            }
        }

        Ok(warp::reply::json(&AccountsResponse { accounts }))
    } else {
        Ok(warp::reply::json(&AccountsResponse { accounts: vec![] }))
    }
}
