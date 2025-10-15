use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_client::PricedToken;
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::types::{call_context::CallContext, utoipa::LiquityV2CollateralWithAddress};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetLiquityV2CollateralsResponse {
    /// The resolved tokens
    resolved_priced_tokens: HashMap<Address, PricedToken>,
    /// The collaterals
    collaterals: Vec<LiquityV2CollateralWithAddress>,
}

/// Gets Liquity v2 collaterals.
///
/// Given a chain id and a Liquity v2 brand, get its supported collaterals.
#[utoipa::path(
    get,
    operation_id = "get-liquity-2-collaterals-v2",
    path = "/liquity-v2/{chainType}/{chainId}/{brand}/collaterals",
    tag = "Liquity v2",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("brand" = String, Path, description = "The Liquity v2 brand."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of collaterals for the specified Liquity v2 brand in the target chain.",
            body = GetLiquityV2CollateralsResponse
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
            .resolve_all_liquity_v2_collaterals_in_chain(chain_type, chain_id, brands)
            .await,
        "Could not resolve Liquity v2 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand}"
    );

    let raw_collaterals = unwrap_or_api_error!(
        raw_collaterals.remove(&brand),
        "No resolved collateral for brand {brand} in chain with type {chain_type} and id {chain_id}"
    );

    let mut resolved_priced_tokens: HashMap<Address, PricedToken> = HashMap::new();
    let mut collaterals: Vec<LiquityV2CollateralWithAddress> =
        Vec::with_capacity(raw_collaterals.len());
    for (address, collateral) in raw_collaterals.into_iter() {
        resolved_priced_tokens.insert(
            address,
            PricedToken {
                decimals: collateral.decimals,
                symbol: collateral.symbol.clone(),
                name: collateral.name.clone(),
                usd_price: collateral.usd_price,
            },
        );
        collaterals.push(LiquityV2CollateralWithAddress {
            address,
            tvl: collateral.tvl.into(),
            usd_tvl: collateral.usd_tvl,
            minted_debt: collateral.minted_debt,
            stability_pool_debt: collateral.stability_pool_debt,
        });
    }

    Ok(warp::reply::json(&GetLiquityV2CollateralsResponse {
        resolved_priced_tokens,
        collaterals,
    }))
}
