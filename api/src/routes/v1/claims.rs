use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use metrom_commons::{
    types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_client::PricedToken;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{routes::v2, types::CallContext};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetClaimsQuery {
    /// The id of the chain for which to fetch the claims.
    pub chain_id: Option<i32>,
    /// The id of the dex for which to fetch the claims.
    pub dex: Option<String>,
    /// The id of the pool for which to fetch the claims.
    pub pool: Option<AmmPoolId>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimsResponse {
    /// The resolved priced tokens
    pub resolved_priced_tokens: HashMap<i32, HashMap<Address, PricedToken>>,
    /// The claims
    pub claims: Vec<v2::claims::ProcessedClaim>,
}

/// Gets a list of available claims.
///
/// Gets a list of available claims on campaign rewards for a given user. It also supports additional filtering rules.
#[utoipa::path(
    get,
    operation_id = "get-claims-v1",
    path = "/claims/{user}",
    tag = "Rewards",
    params(
        ("user" = String, Path, description = "The address of the user for which to fetch the claims."),
        GetClaimsQuery
    ),
    responses(
        (status = 200, description = "The list of claims for the given user, respecting the given filtering rules.", body = ClaimsResponse)
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to have the possibility to explicitly specify the chain type."
)]
pub async fn get_claims(
    call_context: Arc<CallContext>,
    user: Address,
    query: GetClaimsQuery,
) -> Result<impl Reply, Rejection> {
    let mut response = unwrap_or_api_error!(
        v2::claims::get_claims_internal(
            call_context,
            user,
            v2::claims::GetClaimsQuery {
                chain_type: Some(ChainType::Evm),
                chain_id: query.chain_id,
                dex: query.dex,
                pool: query.pool,
            },
        )
        .await,
        "Could not fetch claims"
    );

    Ok(warp::reply::json(&ClaimsResponse {
        resolved_priced_tokens: response
            .resolved_priced_tokens
            .remove(&ChainType::Evm)
            .unwrap_or_default(),
        claims: response.claims,
    }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimAccountsResponse {
    /// All the accounts that have performed at least a claim
    pub accounts: HashMap<i32, HashSet<Address>>,
}

/// All accounts that have claimed.
///
/// Gets a list of those accounts that have claimed rewards on Metrom at least once,
/// enumerated by the chain in which they did the claim(s).
#[utoipa::path(
    get,
    operation_id = "get-claim-accounts-v1",
    path = "/claims/accounts",
    tag = "Rewards",
    responses(
        (
            status = 200,
            description = "The list of the accounts that have claimed at least once, by chain.",
            body = ClaimAccountsResponse
        )
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to have non-EVM chain support."
)]
pub async fn get_claim_accounts(call_context: Arc<CallContext>) -> Result<impl Reply, Rejection> {
    let mut response = unwrap_or_api_error!(
        v2::claims::get_claim_accounts_internal(call_context,).await,
        "Could not claim accounts"
    );

    Ok(warp::reply::json(&ClaimAccountsResponse {
        accounts: response
            .accounts
            .remove(&ChainType::Evm)
            .unwrap_or_default(),
    }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReimbursementsResponse {
    /// The resolved priced tokens
    pub resolved_priced_tokens: HashMap<i32, HashMap<Address, PricedToken>>,
    /// The reimbursements
    pub reimbursements: Vec<v2::claims::ProcessedClaim>,
}

/// Gets a list of available reimbursements.
///
/// Gets a list of available reimbursement of campaign rewards for a given user.
#[utoipa::path(
    get,
    operation_id = "get-reimbursements-v1",
    path = "/reimbursements/{user}",
    tag = "Rewards",
    params(
        ("user" = String, Path, description = "The address of the user for which to fetch the reimbursements.")
    ),
    responses(
        (status = 200, description = "The list of reimbursements for the given user.", body = ReimbursementsResponse)
    )
)]
#[deprecated(note = "This endpoint will only work for EVM chains: use the v2 endpoint instead.")]
pub async fn get_reimbursements(
    call_context: Arc<CallContext>,
    user: Address,
) -> Result<impl Reply, Rejection> {
    let mut response = unwrap_or_api_error!(
        v2::claims::get_reimbursements_internal(call_context, Some(ChainType::Evm), user,).await,
        "Could not fetch reimbursements"
    );

    Ok(warp::reply::json(&ReimbursementsResponse {
        resolved_priced_tokens: response
            .resolved_priced_tokens
            .remove(&ChainType::Evm)
            .unwrap_or_default(),
        reimbursements: response.reimbursements,
    }))
}
