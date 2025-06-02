use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use anyhow::Context;
use futures::{
    stream::{FuturesUnordered, StreamExt},
    TryFutureExt,
};
use metrom_commons::{
    unwrap_or_api_error,
    utoipa::{UtoipaAddress, UtoipaAmmPoolId, UtoipaB256, UtoipaU256},
};
use metrom_resolver_client::ResolverClient;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    db::claims::Claim,
    types::{CallContext, PricedToken},
};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetClaimsQuery {
    /// The id of the chain for which to fetch the claims.
    pub chain_id: Option<i32>,
    /// The id of the dex for which to fetch the claims.
    pub dex: Option<String>,
    /// The id of the pool for which to fetch the claims.
    pub pool: Option<UtoipaAmmPoolId>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedClaim {
    pub chain_id: i32,
    pub campaign_id: UtoipaB256,
    pub token: UtoipaAddress,
    pub amount: UtoipaU256,
    pub proof: Vec<UtoipaB256>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimsResponse {
    pub resolved_priced_tokens: HashMap<i32, HashMap<UtoipaAddress, PricedToken>>,
    pub claims: Vec<ProcessedClaim>,
}

/// Gets a list of available claims.
///
/// Gets a list of available claims on campaign rewards for a given user. It also supports additional filtering rules.
#[utoipa::path(
    get,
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
pub async fn get_claims(
    call_context: Arc<CallContext>,
    user: Address,
    query: GetClaimsQuery,
) -> Result<impl Reply, Rejection> {
    let claims = unwrap_or_api_error!(
        call_context
            .db
            .get_claims(
                user,
                query.chain_id,
                query.dex.as_ref(),
                query.pool.map(|pool| pool.0),
            )
            .await,
        "Could not get claims from the database for user {user}"
    );

    Ok(warp::reply::json(&unwrap_or_api_error!(
        process_claims(claims, call_context.resolver.clone()).await,
        "Could not process claims for user {user}"
    )))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimAccountsResponse {
    pub accounts: HashMap<i32, HashSet<UtoipaAddress>>,
}

/// All accounts that have claimed.
///
/// Gets a list of those accounts that have claimed rewards on Metrom at least once,
/// enumerated by the chain in which they did the claim(s).
#[utoipa::path(
    get,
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
pub async fn get_claim_accounts(call_context: Arc<CallContext>) -> Result<impl Reply, Rejection> {
    let mut futures = call_context
        .chain_context
        .values()
        .map(|chain_context| {
            chain_context
                .metrom_subgraph_client
                .fetch_claim_accounts()
                .map_ok(|accounts| (chain_context.chain_id, accounts))
        })
        .collect::<FuturesUnordered<_>>();

    let mut accounts = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, accounts_in_chain) =
            unwrap_or_api_error!(result, "Could not fetch claim accounts");
        accounts.insert(
            chain_id,
            accounts_in_chain.into_iter().map(UtoipaAddress).collect(),
        );
    }

    Ok(warp::reply::json(&ClaimAccountsResponse { accounts }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReimbursementsResponse {
    pub resolved_priced_tokens: HashMap<i32, HashMap<UtoipaAddress, PricedToken>>,
    pub reimbursements: Vec<ProcessedClaim>,
}

/// Gets a list of available reimbursements.
///
/// Gets a list of available reimbursement of campaign rewards for a given user.
#[utoipa::path(
    get,
    path = "/reimbursements/{user}",
    tag = "Rewards",
    params(
        ("user" = String, Path, description = "The address of the user for which to fetch the reimbursements.")
    ),
    responses(
        (status = 200, description = "The list of reimbursements for the given user.", body = ReimbursementsResponse)
    )
)]
pub async fn get_reimbursements(
    call_context: Arc<CallContext>,
    user: Address,
) -> Result<impl Reply, Rejection> {
    let mut futures = call_context
        .chain_context
        .values()
        .map(|chain_context| {
            chain_context
                .metrom_subgraph_client
                .fetch_campaign_ids_by_owner(user)
                .map_ok(|ids| (chain_context.chain_id, ids))
        })
        .collect::<FuturesUnordered<_>>();

    let mut chain_id_campaign_id_tuples = vec![];
    while let Some(result) = futures.next().await {
        let (chain_id, campaign_ids) =
            unwrap_or_api_error!(result, "Could not fetch campaign ids owned by {user}");
        chain_id_campaign_id_tuples.extend(
            campaign_ids
                .into_iter()
                .map(|campaign_id| (chain_id, campaign_id)),
        );
    }

    let reimbursements = unwrap_or_api_error!(
        call_context
            .db
            .get_reimbursements(chain_id_campaign_id_tuples)
            .await,
        "Could not get reimbursements for user {user} from the database"
    );

    let response = unwrap_or_api_error!(
        process_claims(reimbursements, call_context.resolver.clone()).await,
        "Could not process reimbursements for user {user}"
    );

    Ok(warp::reply::json(&ReimbursementsResponse {
        resolved_priced_tokens: response.resolved_priced_tokens,
        reimbursements: response.claims,
    }))
}

async fn process_claims(
    claims: Vec<Claim>,
    resolver: Arc<ResolverClient>,
) -> anyhow::Result<ClaimsResponse> {
    if claims.is_empty() {
        return Ok(ClaimsResponse {
            resolved_priced_tokens: HashMap::new(),
            claims: vec![],
        });
    }

    let reward_token_addresses_by_chain: HashMap<i32, HashSet<Address>> = claims.iter().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, claim| {
            acc.entry(claim.chain_id)
                .or_default()
                .insert(claim.token_address);
            acc
        },
    );

    let resolved_priced_tokens_by_chain = resolver
        .resolve_priced_tokens(reward_token_addresses_by_chain)
        .await
        .context("Could not resolve reward tokens")?;

    let mut processed_claims = vec![];
    for claim in claims.into_iter() {
        let chain_id = claim.chain_id;

        if !resolved_priced_tokens_by_chain
            .get(&chain_id)
            .with_context(|| {
                format!(
                    "Could not find resolved reward tokens for chain with id {}",
                    chain_id,
                )
            })?
            .contains_key(&claim.token_address)
        {
            anyhow::bail!(
                "Could not find resolved reward token with address {} for chain with id {}",
                claim.token_address,
                chain_id
            )
        }

        processed_claims.push(ProcessedClaim {
            chain_id: claim.chain_id,
            campaign_id: claim.campaign_id.into(),
            token: claim.token_address.into(),
            amount: claim.amount.into(),
            proof: claim.proof.into_iter().map(UtoipaB256).collect(),
        });
    }

    Ok(ClaimsResponse {
        resolved_priced_tokens: resolved_priced_tokens_by_chain
            .into_iter()
            .map(|(chain_id, tokens)| {
                (
                    chain_id,
                    tokens
                        .into_iter()
                        .map(|(address, token)| {
                            (
                                UtoipaAddress(address),
                                PricedToken {
                                    decimals: token.decimals,
                                    symbol: token.symbol,
                                    name: token.name,
                                    usd_price: token.usd_price,
                                },
                            )
                        })
                        .collect(),
                )
            })
            .collect(),
        claims: processed_claims,
    })
}
