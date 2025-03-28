use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use metrom_commons::{unwrap_or_api_error, utoipa::UtoipaAddress};
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::types::{CallContext, LiquityV2CollateralWithAddress, Token};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetLiquityV2CollateralsResponse {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    collaterals: Vec<LiquityV2CollateralWithAddress>,
}

/// Gets Liquity v2 collaterals.
///
/// Given a chain id and a Liquity v2 brand, get its supported collaterals.
#[utoipa::path(
    get,
    path = "/liquity-v2/{chainId}/{brand}/collaterals",
    tag = "Liquity v2",
    params(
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
    chain_id: i32,
    brand: String,
) -> Result<impl Reply, Rejection> {
    let mut brands = HashSet::new();
    brands.insert(brand.clone());

    let mut raw_collaterals = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_all_liquity_v2_collaterals_in_chain(chain_id, brands)
            .await,
        "Could not resolve Liquity v2 collaterals in chain {chain_id} for brand {brand}"
    );

    let raw_collaterals = unwrap_or_api_error!(
        raw_collaterals.remove(&brand),
        "No resolved collateral for brand {brand} in chain with id {chain_id}"
    );

    let mut resolved_tokens: HashMap<UtoipaAddress, Token> = HashMap::new();
    let mut collaterals: Vec<LiquityV2CollateralWithAddress> =
        Vec::with_capacity(raw_collaterals.len());
    for (address, collateral) in raw_collaterals.into_iter() {
        resolved_tokens.insert(
            address.into(),
            Token {
                decimals: collateral.decimals,
                symbol: collateral.symbol.clone(),
                name: collateral.name.clone(),
            },
        );
        collaterals.push(LiquityV2CollateralWithAddress {
            address: address.into(),
            tvl: collateral.tvl.0.into(),
            usd_tvl: collateral.usd_tvl,
            minted_debt: collateral.minted_debt,
            stability_pool_debt: collateral.stability_pool_debt,
        });
    }

    Ok(warp::reply::json(&GetLiquityV2CollateralsResponse {
        resolved_tokens,
        collaterals,
    }))
}
