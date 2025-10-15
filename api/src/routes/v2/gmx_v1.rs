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

use crate::types::{call_context::CallContext, utoipa::GmxV1CollateralWithAddress};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetGmxV1CollateralsResponse {
    /// The resolved tokens
    resolved_tokens: HashMap<Address, Token>,
    /// The collaterals
    collaterals: Vec<GmxV1CollateralWithAddress>,
}

/// Gets GMX v1 collaterals.
///
/// Given a chain id and a GMX v1 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-gmx-v1-collaterals-v2",
    path = "/gmx-v1/{chainType}/{chainId}/{brand}/collaterals",
    tag = "GMX v1",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The GMX v1 brand."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified GMX v1 brand in the target chain.",
            body = GetGmxV1CollateralsResponse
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
            .resolve_all_gmx_v1_collaterals_in_chain(chain_type, chain_id, brands)
            .await,
        "Could not resolve GMX v1 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand}"
    );

    let raw_collaterals = unwrap_or_api_error!(
        raw_collaterals.remove(&brand),
        "No resolved collateral for brand {brand} in chain with type {chain_type} and id {chain_id}"
    );

    let mut resolved_tokens: HashMap<Address, Token> = HashMap::new();
    let mut collaterals: Vec<GmxV1CollateralWithAddress> =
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
        collaterals.push(GmxV1CollateralWithAddress {
            address,
            tvl: collateral.tvl.into(),
            usd_tvl: collateral.usd_tvl,
        });
    }

    Ok(warp::reply::json(&GetGmxV1CollateralsResponse {
        resolved_tokens,
        collaterals,
    }))
}
