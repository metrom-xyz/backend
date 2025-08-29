use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_client::Token;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::types::{AaveV3CollateralWithAddress, CallContext};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetAaveV3CollateralsResponse {
    /// The resolved tokens
    resolved_tokens: HashMap<Address, Token>,
    /// The collaterals
    collaterals: Vec<AaveV3CollateralWithAddress>,
}

/// Gets Aave v3 collaterals.
///
/// Given a chain id and a Aave v3 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-aave-v3-collaterals",
    path = "/aave-v3/{chainType}/{chainId}/{brand}/collaterals",
    tag = "Aave v3",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Aave v3 brand."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified Aave v3 brand in the target chain.",
            body = GetAaveV3CollateralsResponse
        )
    )
)]
pub async fn get_collaterals(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
) -> Result<impl Reply, Rejection> {
    let mut brands = HashSet::new();
    brands.insert(brand.clone());

    let mut raw_collaterals = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_all_aave_v3_collaterals_in_chain(chain_type, chain_id, brands)
            .await,
        "Could not resolve Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand}"
    );

    let raw_collaterals = unwrap_or_api_error!(
        raw_collaterals.remove(&brand),
        "No resolved collateral for brand {brand} in chain with type {chain_type} and id {chain_id}"
    );

    let mut resolved_tokens: HashMap<Address, Token> = HashMap::new();
    let mut collaterals: Vec<AaveV3CollateralWithAddress> =
        Vec::with_capacity(raw_collaterals.len());
    for (address, collateral) in raw_collaterals.into_iter() {
        resolved_tokens.insert(
            address,
            Token {
                decimals: collateral.decimals,
                symbol: collateral.symbol,
                name: collateral.name,
            },
        );
        collaterals.push(AaveV3CollateralWithAddress {
            address,
            supply: collateral.supply.into(),
            usd_supply: collateral.usd_supply,
            debt: collateral.debt.into(),
            usd_debt: collateral.usd_debt,
        });
    }

    Ok(warp::reply::json(&GetAaveV3CollateralsResponse {
        resolved_tokens,
        collaterals,
    }))
}
