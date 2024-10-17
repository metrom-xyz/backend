use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{Address, B256};
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::subgraphs::SerdeU256;
use metrom_resolver_client::{PricedToken, ResolveError, ResolverClient};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use warp::{Rejection, Reply};

use crate::{
    db::claims::Claim,
    error::{ApiError, GetClaimsError, GetReimbursementsError},
    types::CallContext,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetClaimsQuery {
    pub user: Address,
    pub chain_id: Option<i32>,
    pub amm: Option<String>,
    pub pool: Option<Address>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedClaim {
    pub chain_id: i32,
    pub campaign_id: B256,
    pub token: PricedToken,
    pub amount: SerdeU256,
    pub proof: Vec<B256>,
}

pub async fn get_claims(
    call_context: Arc<CallContext>,
    query: GetClaimsQuery,
) -> Result<impl Reply, Rejection> {
    let claims = call_context
        .db
        .get_claims(query.user, query.chain_id, query.amm.as_ref(), query.pool)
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetReimbursementsQuery {
    pub user: Address,
}

pub async fn get_reimbursements(
    call_context: Arc<CallContext>,
    query: GetReimbursementsQuery,
) -> Result<impl Reply, Rejection> {
    let mut futures = call_context
        .metrom_subgraph_clients
        .iter()
        .map(|subgraph| subgraph.fetch_campaign_ids_by_owner(query.user))
        .collect::<FuturesUnordered<_>>();

    let mut chain_id_campaign_id_tuples = vec![];
    while let Some(result) = futures.next().await {
        let (chain_id, campaign_ids) = result.map_err(|err| {
            warp::reject::custom(ApiError::GetReimbursements(
                query.user,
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
                query.user,
                GetReimbursementsError::ReadClaims(err),
            ))
        })?;

    Ok(warp::reply::json(
        &process_claims(reimbursements, call_context.resolver.clone())
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetReimbursements(
                    query.user,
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
            token: resolved_token,
            amount: claim.amount.into(),
            proof: claim.proof,
        });
    }

    Ok(processed_claims)
}
