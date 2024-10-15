use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{Address, B256};
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::subgraphs::SerdeU256;
use metrom_resolver_client::{ResolveError, ResolverClient, Token};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use warp::{Rejection, Reply};

use crate::{
    db::claims::Claim,
    error::{ApiError, GetClaimsError, GetReimboursementsError},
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
pub struct ProcessedToken {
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
    pub token: ProcessedToken,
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
pub struct GetReimboursementsQuery {
    pub user: Address,
}

pub async fn get_reimboursements(
    call_context: Arc<CallContext>,
    query: GetReimboursementsQuery,
) -> Result<impl Reply, Rejection> {
    let mut futures = call_context
        .metrom_subgraph_clients
        .iter()
        .map(|subgraph| subgraph.fetch_campaign_ids_by_owner(query.user))
        .collect::<FuturesUnordered<_>>();

    let mut chain_id_campaign_id_tuples = vec![];
    while let Some(result) = futures.next().await {
        let (chain_id, campaign_ids) = result.map_err(|err| {
            warp::reject::custom(ApiError::GetReimboursements(
                query.user,
                GetReimboursementsError::FetchCampaignIdsByOwner(err),
            ))
        })?;
        chain_id_campaign_id_tuples.extend(
            campaign_ids
                .into_iter()
                .map(|campaign_id| (chain_id, campaign_id)),
        );
    }

    let reimboursements = call_context
        .db
        .get_reimboursements(chain_id_campaign_id_tuples)
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetReimboursements(
                query.user,
                GetReimboursementsError::ReadClaims(err),
            ))
        })?;

    Ok(warp::reply::json(
        &process_claims(reimboursements, call_context.resolver.clone())
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetReimboursements(
                    query.user,
                    GetReimboursementsError::ProcessClaims(err),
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
    #[error("Could not process claim")]
    ProcessClaim(#[source] ProcessClaimError),
}

async fn process_claims(
    claims: Vec<Claim>,
    resolver: Arc<ResolverClient>,
) -> Result<Vec<ProcessedClaim>, ProcessClaimsError> {
    let reward_token_addresses_by_chain: HashMap<i32, HashSet<Address>> = claims.iter().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, reimboursement| {
            acc.entry(reimboursement.chain_id)
                .or_default()
                .insert(reimboursement.token_address);
            acc
        },
    );

    let resolved_tokens_by_chain = resolver
        .resolve_tokens(reward_token_addresses_by_chain, true)
        .await
        .map_err(ProcessClaimsError::Resolve)?;

    let mut processed_claims = vec![];
    for campaign in claims.into_iter() {
        let chain_id = campaign.chain_id;
        processed_claims.push(
            process_claim(
                campaign,
                resolved_tokens_by_chain
                    .get(&chain_id)
                    .ok_or(ProcessClaimsError::NoResolvedTokens(chain_id))?,
            )
            .map_err(ProcessClaimsError::ProcessClaim)?,
        );
    }

    Ok(processed_claims)
}

#[derive(Error, Debug)]
pub enum ProcessClaimError {
    #[error("Could not find resolved reward token with address {0}")]
    NoResolvedToken(Address),
    #[error("USD price is none for token with address {0}")]
    NoUsdPrice(Address),
}

fn process_claim(
    claim: Claim,
    resolved_reward_tokens: &HashMap<Address, Token>,
) -> Result<ProcessedClaim, ProcessClaimError> {
    let resolved_token = resolved_reward_tokens
        .get(&claim.token_address)
        .ok_or(ProcessClaimError::NoResolvedToken(claim.token_address))?
        .clone();

    let token_usd_price = resolved_token
        .usd_price
        .ok_or(ProcessClaimError::NoUsdPrice(claim.token_address))?;

    Ok(ProcessedClaim {
        chain_id: claim.chain_id,
        campaign_id: claim.campaign_id,
        token: ProcessedToken {
            decimals: resolved_token.decimals,
            name: resolved_token.name,
            symbol: resolved_token.symbol,
            usd_price: token_usd_price,
        },
        amount: claim.amount.into(),
        proof: claim.proof,
    })
}
