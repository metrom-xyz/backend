use std::{collections::HashSet, sync::Arc};

use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use reqwest::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::types::{call_context::CallContext, utoipa::AaveV3Collateral};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetAaveV3CollateralsResponse {
    /// The collaterals
    collaterals: Vec<AaveV3Collateral>,
}

/// Gets Aave v3 collaterals.
///
/// Given a chain id and a Aave v3 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-aave-v3-collaterals",
    path = "/aave-v3/{chainType}/{chainId}/{brand}/{market}/collaterals",
    tag = "Aave v3",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Aave v3 brand."),
        ("market" = Address, Path, description = "The Aave v3 market."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified Aave v3 brand and market in the target chain.",
            body = GetAaveV3CollateralsResponse
        )
    )
)]
pub async fn get_collaterals(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
    market: Address,
) -> Result<impl Reply, Rejection> {
    let raw_collaterals = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_aave_v3_collaterals_in_chain_for_brand_and_market(
                chain_type,
                chain_id,
                brand.clone(),
                market,
                HashSet::new()
            )
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand} and market {market}"
    );

    let mut collaterals: Vec<AaveV3Collateral> = Vec::with_capacity(raw_collaterals.len());
    for (address, collateral) in raw_collaterals.into_iter() {
        collaterals.push(AaveV3Collateral {
            address,
            decimals: collateral.decimals,
            symbol: collateral.symbol,
            name: collateral.name,
            supply: collateral.supply.into(),
            usd_supply: collateral.usd_supply,
            net_supply: collateral.net_supply.into(),
            usd_net_supply: collateral.usd_net_supply,
            debt: collateral.debt.into(),
            usd_debt: collateral.usd_debt,
        });
    }

    Ok(warp::reply::json(&GetAaveV3CollateralsResponse {
        collaterals,
    }))
}
