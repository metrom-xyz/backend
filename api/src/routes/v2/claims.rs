use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::B256;
use anyhow::Context;
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{
        ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType,
        serde::SerdeU256,
    },
    unwrap_or_api_error,
};
use metrom_resolver_client::{PricedToken, ResolverClient};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{db::claims::Claim, types::CallContext};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetClaimsQuery {
    /// The id of the chain for which to fetch the claims.
    pub chain_type: Option<ChainType>,
    /// The id of the chain for which to fetch the claims.
    pub chain_id: Option<i32>,
    /// The id of the dex for which to fetch the claims.
    pub dex: Option<String>,
    /// The id of the pool for which to fetch the claims.
    pub pool: Option<AmmPoolId>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedClaim {
    /// The type of the chain.
    pub chain_type: ChainType,
    /// The id of the chain.
    pub chain_id: i32,
    #[schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001")]
    /// The id of the linked campaign.
    pub campaign_id: B256,
    /// The token for the claim.
    pub token: Address,
    #[schema(value_type = String, example = "100000000000000")]
    /// The claim amount.
    pub amount: SerdeU256,
    #[schema(value_type = Vec<String>)]
    /// The inclusion proof to present to process the claim.
    pub proof: Vec<B256>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimsResponse {
    /// The resolved priced tokens
    pub resolved_priced_tokens: ByChainTypeAndId<HashMap<Address, PricedToken>>,
    /// The claims
    pub claims: Vec<ProcessedClaim>,
}

/// Gets a list of available claims.
///
/// Gets a list of available claims on campaign rewards for a given user. It also supports additional filtering rules.
#[utoipa::path(
    get,
    operation_id = "get-claims-v2",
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
    Ok(warp::reply::json(&unwrap_or_api_error!(
        get_claims_internal(call_context, user, query).await,
        "Could not fetch claims"
    )))
}

pub async fn get_claims_internal(
    call_context: Arc<CallContext>,
    user: Address,
    query: GetClaimsQuery,
) -> anyhow::Result<ClaimsResponse> {
    let claims = call_context
        .db
        .get_claims(
            user,
            query.chain_type,
            query.chain_id,
            query.dex.as_ref(),
            query.pool,
        )
        .await
        .with_context(|| format!("Could not get claims from the database for user {user}"))?;

    process_claims(claims, call_context.resolver.clone()).await
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimAccountsResponse {
    /// All the accounts that have performed at least a claim
    pub accounts: ByChainTypeAndId<HashSet<Address>>,
}

/// All accounts that have claimed.
///
/// Gets a list of those accounts that have claimed rewards on Metrom at least once,
/// enumerated by the chain in which they did the claim(s).
#[utoipa::path(
    get,
    operation_id = "get-claim-accounts-v2",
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
    Ok(warp::reply::json(&unwrap_or_api_error!(
        get_claim_accounts_internal(call_context).await,
        "Could not fetch claim accounts"
    )))
}

pub async fn get_claim_accounts_internal(
    call_context: Arc<CallContext>,
) -> anyhow::Result<ClaimAccountsResponse> {
    let mut futures = FuturesUnordered::<_>::new();
    for (chain_type, chains) in call_context.chain_context.iter() {
        for (chain_id, chain_context) in chains.iter() {
            futures.push(
                chain_context
                    .data_sources
                    .try_get_metrom(*chain_type, *chain_id)
                    .context("No Metrom data source")?
                    .fetch_claim_accounts()
                    .map_ok(|accounts| (*chain_type, *chain_id, accounts)),
            );
        }
    }

    let mut accounts: ByChainTypeAndId<HashSet<Address>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, accounts_in_chain) =
            result.context("Could not fetch claim accounts")?;
        accounts
            .entry(chain_type)
            .or_default()
            .insert(chain_id, accounts_in_chain);
    }

    Ok(ClaimAccountsResponse { accounts })
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReimbursementsResponse {
    /// The resolved priced tokens
    pub resolved_priced_tokens: ByChainTypeAndId<HashMap<Address, PricedToken>>,
    /// The reimbursements
    pub reimbursements: Vec<ProcessedClaim>,
}

/// Gets a list of available reimbursements.
///
/// Gets a list of available reimbursement of campaign rewards for a given user.
#[utoipa::path(
    get,
    operation_id = "get-reimbursements-v2",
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
    Ok(warp::reply::json(&unwrap_or_api_error!(
        get_reimbursements_internal(call_context, None, user).await,
        "Could not fetch reimbursements"
    )))
}

pub async fn get_reimbursements_internal(
    call_context: Arc<CallContext>,
    chain_type: Option<ChainType>,
    user: Address,
) -> anyhow::Result<ReimbursementsResponse> {
    let mut futures = FuturesUnordered::<_>::new();
    for (context_chain_type, chains) in call_context.chain_context.iter() {
        if chain_type.is_some_and(|chain_type| chain_type != *context_chain_type) {
            continue;
        }

        for (chain_id, chain_context) in chains.iter() {
            futures.push(
                chain_context
                    .data_sources
                    .try_get_metrom(*context_chain_type, *chain_id)
                    .context("No Metrom data source")?
                    .fetch_campaign_ids_by_owner(user)
                    .map_ok(|ids| {
                        ids.into_iter()
                            .map(|id| (*context_chain_type, *chain_id, id))
                    }),
            );
        }
    }

    let mut tuples = vec![];
    while let Some(result) = futures.next().await {
        tuples.extend(
            result.with_context(|| format!("Could not fetch campaign ids owned by {user}"))?,
        );
    }

    let reimbursements = call_context
        .db
        .get_reimbursements(tuples)
        .await
        .with_context(|| {
            format!("Could not get reimbursements for user {user} from the database")
        })?;

    let processed_reimbursements = process_claims(reimbursements, call_context.resolver.clone())
        .await
        .with_context(|| format!("Could not process reimbursements for user {user}"))?;

    Ok(ReimbursementsResponse {
        resolved_priced_tokens: processed_reimbursements.resolved_priced_tokens,
        reimbursements: processed_reimbursements.claims,
    })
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

    let reward_token_addresses_selector = claims.iter().fold(
        HashMap::new(),
        |mut acc: ByChainTypeAndId<HashSet<Address>>, claim| {
            acc.entry(claim.chain_type)
                .or_default()
                .entry(claim.chain_id)
                .or_default()
                .insert(claim.token_address);
            acc
        },
    );

    let resolved_priced_tokens_by_chain = resolver
        .resolve_priced_tokens(reward_token_addresses_selector)
        .await
        .context("Could not resolve reward tokens")?;

    let mut processed_claims = vec![];
    for claim in claims.into_iter() {
        let chain_type = claim.chain_type;
        let chain_id = claim.chain_id;

        if !resolved_priced_tokens_by_chain
            .get(&chain_type)
            .with_context(|| {
                format!("Could not find resolved reward tokens for chain type {chain_type}")
            })?
            .get(&chain_id)
            .with_context(|| {
                format!("Could not find resolved reward tokens for chain type {chain_type} and id {chain_id}")
            })?
            .contains_key(&claim.token_address)
        {
            anyhow::bail!(
                "Could not find resolved reward token with address {} for chain with type {} and id {}",
                claim.token_address,
                chain_type,
                chain_id
            )
        }

        processed_claims.push(ProcessedClaim {
            chain_type,
            chain_id,
            campaign_id: claim.campaign_id,
            token: claim.token_address,
            amount: claim.amount.into(),
            proof: claim.proof,
        });
    }

    Ok(ClaimsResponse {
        resolved_priced_tokens: resolved_priced_tokens_by_chain,
        claims: processed_claims,
    })
}
