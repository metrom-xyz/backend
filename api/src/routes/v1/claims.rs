use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{Address, B256};
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::subgraphs::SerdeU256;
use metrom_resolver_client::{ResolveError, ResolverClient};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use warp::{Rejection, Reply};

use crate::{
    db::claims::Claim,
    routes::v1::error::{ApiError, GetClaimsError, GetReimbursementsError},
    types::CallContext,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetClaimsQuery {
    pub chain_id: Option<i32>,
    pub amm: Option<String>,
    pub pool: Option<Address>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PricedTokenWithAddress {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedClaim {
    pub chain_id: i32,
    pub campaign_id: B256,
    pub token: PricedTokenWithAddress,
    pub amount: SerdeU256,
    pub proof: Vec<B256>,
}

/// Gets a list of available claims.
///
/// Gets a list of available claims on campiagn rewards for a given user. It also supports additional filtering rules.
#[utoipa::path(
    get,
    path = "/claims",
    tag = "Rewards",
    params(
        ("user" = String, Path, description = "The address of the user for which to fetch the claims."),
        ("chainId" = Option<i32>, Query, description = "The id of the chain for which to fetch the claims."),
        ("amm" = Option<String>, Query, description = "The id of the AMM for which to fetch the claims."),
        ("pool" = Option<String>, Query, description = "The address of the pool for which to fetch the claims."),
    ),
    responses(
        (status = 200, description = "The list of claims for the given user, respecting the given filtering rules.")
    )
)]
pub async fn get_claims(
    call_context: Arc<CallContext>,
    user: Address,
    query: GetClaimsQuery,
) -> Result<impl Reply, Rejection> {
    let claims = call_context
        .db
        .get_claims(user, query.chain_id, query.amm.as_ref(), query.pool)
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
        (status = 200, description = "The list of reimbursements for the given user.")
    )
)]
pub async fn get_reimbursements(
    call_context: Arc<CallContext>,
    user: Address,
) -> Result<impl Reply, Rejection> {
    let mut futures = call_context
        .metrom_subgraph_clients
        .iter()
        .map(|subgraph| subgraph.fetch_campaign_ids_by_owner(user))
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

    Ok(warp::reply::json(
        &process_claims(reimbursements, call_context.resolver.clone())
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetReimbursements(
                    user,
                    GetReimbursementsError::ProcessClaims(err),
                ))
            })?,
    ))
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
) -> Result<Vec<ProcessedClaim>, ProcessClaimsError> {
    let reward_token_addresses_by_chain: HashMap<i32, HashSet<Address>> = claims.iter().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, reimbursement| {
            acc.entry(reimbursement.chain_id)
                .or_default()
                .insert(reimbursement.token_address);
            acc
        },
    );

    let resolved_tokens_by_chain = resolver
        .resolve_priced_tokens(reward_token_addresses_by_chain)
        .await
        .map_err(ProcessClaimsError::Resolve)?;

    let mut processed_claims = vec![];
    for claim in claims.into_iter() {
        let chain_id = claim.chain_id;

        let resolved_token = resolved_tokens_by_chain
            .get(&chain_id)
            .ok_or(ProcessClaimsError::NoResolvedTokens(chain_id))?
            .get(&claim.token_address)
            .ok_or(ProcessClaimsError::NoResolvedToken(
                chain_id,
                claim.token_address,
            ))?
            .clone();

        processed_claims.push(ProcessedClaim {
            chain_id: claim.chain_id,
            campaign_id: claim.campaign_id,
            token: PricedTokenWithAddress {
                address: claim.token_address,
                decimals: resolved_token.decimals,
                symbol: resolved_token.symbol,
                name: resolved_token.name,
                usd_price: resolved_token.usd_price,
            },
            amount: claim.amount.into(),
            proof: claim.proof,
        });
    }

    Ok(processed_claims)
}
