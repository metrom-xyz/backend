use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_client::{ResolveError, ResolverClient};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    db::claims::Claim,
    routes::v1::error::{ApiError, GetClaimsError, GetReimbursementsError},
    types::{CallContext, PricedToken, UtoipaAddress, UtoipaB256, UtoipaU256},
};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetClaimsQuery {
    /// The id of the chain for which to fetch the claims.
    pub chain_id: Option<i32>,
    /// The id of the dex for which to fetch the claims.
    pub dex: Option<String>,
    /// The address of the pool for which to fetch the claims.
    pub pool: Option<UtoipaAddress>,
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
    let claims = call_context
        .db
        .get_claims(
            user,
            query.chain_id,
            query.dex.as_ref(),
            query.pool.map(|pool| pool.0),
        )
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetClaims(GetClaimsError::ReadClaims(err)))
        })?;

    Ok(warp::reply::json(
        &process_claims(claims, call_context.resolver.clone())
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetClaims(GetClaimsError::ProcessClaims(err)))
            })?,
    ))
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
        })
        .collect::<FuturesUnordered<_>>();

    let mut chain_id_campaign_id_tuples = vec![];
    while let Some(result) = futures.next().await {
        let (chain_id, campaign_ids) = result.map_err(|err| {
            warp::reject::custom(ApiError::GetReimbursements(
                user,
                GetReimbursementsError::FetchCampaignIdsByOwner(err),
            ))
        })?;
        chain_id_campaign_id_tuples.extend(
            campaign_ids
                .into_iter()
                .map(|campaign_id| (chain_id, campaign_id)),
        );
    }

    let reimbursements = call_context
        .db
        .get_reimbursements(chain_id_campaign_id_tuples)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetReimbursements(
                user,
                GetReimbursementsError::ReadClaims(err),
            ))
        })?;

    let response = process_claims(reimbursements, call_context.resolver.clone())
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetReimbursements(
                user,
                GetReimbursementsError::ProcessClaims(err),
            ))
        })?;

    Ok(warp::reply::json(&ReimbursementsResponse {
        resolved_priced_tokens: response.resolved_priced_tokens,
        reimbursements: response.claims,
    }))
}

#[derive(Error, Debug)]
pub enum ProcessClaimsError {
    #[error("Could not resolve reward tokens")]
    Resolve(#[source] ResolveError),
    #[error("Could not find resolved reward tokens for chain with id {0}")]
    NoResolvedTokens(i32),
    #[error("Could not find resolved reward token with address {1} for chain with id {0}")]
    NoResolvedToken(i32, Address),
}

async fn process_claims(
    claims: Vec<Claim>,
    resolver: Arc<ResolverClient>,
) -> Result<ClaimsResponse, ProcessClaimsError> {
    if claims.is_empty() {
        return Ok(ClaimsResponse {
            resolved_priced_tokens: HashMap::new(),
            claims: vec![],
        });
    }

    let reward_token_addresses_by_chain: HashMap<i32, HashSet<Address>> = claims.iter().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, reimbursement| {
            acc.entry(reimbursement.chain_id)
                .or_default()
                .insert(reimbursement.token_address);
            acc
        },
    );

    let resolved_priced_tokens_by_chain = resolver
        .resolve_priced_tokens(reward_token_addresses_by_chain)
        .await
        .map_err(ProcessClaimsError::Resolve)?;

    let mut processed_claims = vec![];
    for claim in claims.into_iter() {
        let chain_id = claim.chain_id;

        if !resolved_priced_tokens_by_chain
            .get(&chain_id)
            .ok_or(ProcessClaimsError::NoResolvedTokens(chain_id))?
            .contains_key(&claim.token_address)
        {
            return Err(ProcessClaimsError::NoResolvedToken(
                chain_id,
                claim.token_address,
            ));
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
        claims: processed_claims,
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
    })
}
