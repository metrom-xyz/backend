use std::{collections::HashMap, sync::Arc};

use metrom_commons::{unwrap_or_api_error, utoipa::UtoipaAddress};
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::types::{AmpedCollateralWithAddress, CallContext, Token};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetAmpedCollateralsResponse {
    resolved_tokens: HashMap<UtoipaAddress, Token>,
    collaterals: Vec<AmpedCollateralWithAddress>,
}

/// Gets Amped collaterals.
///
/// Given a chain id, gets that chain's Amped deployment's supported collaterals, if a deployment is available.
#[utoipa::path(
    get,
    path = "/amped/{chainId}/collaterals",
    tag = "Amped",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
    ),
    responses(
        (
            status = 200,
            description = "A full list of supported collaterals for the Amped deployment on the target chain.",
            body = GetAmpedCollateralsResponse
        )
    )
)]
pub async fn get_collaterals(
    call_context: Arc<CallContext>,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    let raw_collaterals = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_all_amped_collaterals_in_chain(chain_id)
            .await,
        "Could not resolve Amped collaterals in chain {chain_id}"
    );

    let mut resolved_tokens: HashMap<UtoipaAddress, Token> = HashMap::new();
    let mut collaterals: Vec<AmpedCollateralWithAddress> =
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
        collaterals.push(AmpedCollateralWithAddress {
            address: address.into(),
            tvl: collateral.tvl.into(),
            usd_tvl: collateral.usd_tvl,
        });
    }

    Ok(warp::reply::json(&GetAmpedCollateralsResponse {
        resolved_tokens,
        collaterals,
    }))
}
