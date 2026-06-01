use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::B256;
use anyhow::Context;
use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::{
    http::ApiError,
    types::{
        ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId,
        chain_scoped_address::ChainScopedAddress, chain_scoped_b256::ChainScopedB256,
        chain_type::ChainType, serde::SerdeU256,
    },
};
use metrom_resolver_client::{PricedToken, ResolverClient};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{db::claims::Claim, types::call_context::CallContext};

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
    pub campaign_id: ChainScopedB256,
    /// The token for the claim.
    pub token: ChainScopedAddress,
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
    pub resolved_priced_tokens: ByChainTypeAndId<HashMap<ChainScopedAddress, PricedToken>>,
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
    State(call_context): State<Arc<CallContext>>,
    Path(user): Path<Address>,
    AxumQuery(query): AxumQuery<GetClaimsQuery>,
) -> Result<Json<ClaimsResponse>, ApiError> {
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
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not get claims from the database for user {user}"),
            cause: Some(cause),
        })?;

    let claims = claims
        .into_iter()
        .filter(|claim| {
            call_context
                .chain_context
                .get(&claim.chain_type)
                .is_some_and(|by_chain_type| by_chain_type.contains_key(&claim.chain_id))
        })
        .collect();

    let processed = process_claims(claims, call_context.resolver.clone())
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not process claims".into(),
            cause: Some(cause),
        })?;

    Ok(Json(processed))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimAccountsResponse {
    /// All the accounts that have performed at least a claim
    pub accounts: ByChainTypeAndId<HashSet<ChainScopedAddress>>,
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
pub async fn get_claim_accounts(
    State(call_context): State<Arc<CallContext>>,
) -> Result<Json<ClaimAccountsResponse>, ApiError> {
    let mut futures = FuturesUnordered::<_>::new();
    for (chain_type, chains) in call_context.chain_context.iter() {
        for chain_id in chains.keys() {
            let chain_type = *chain_type;
            let chain_id = *chain_id;
            let resolver = call_context.resolver.clone();
            futures.push(async move {
                resolver
                    .resolve_claim_accounts_in_chain(chain_type, chain_id)
                    .await
                    .map(|accounts| (chain_type, chain_id, accounts))
                    .map_err(anyhow::Error::from)
            });
        }
    }

    let mut accounts: ByChainTypeAndId<HashSet<ChainScopedAddress>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, accounts_in_chain) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve claim accounts".into(),
            cause: Some(cause),
        })?;
        let scoped_accounts = accounts_in_chain
            .into_iter()
            .map(|address| ChainScopedAddress::new(chain_type, address))
            .collect();
        accounts
            .entry(chain_type)
            .or_default()
            .insert(chain_id, scoped_accounts);
    }

    Ok(Json(ClaimAccountsResponse { accounts }))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReimbursementsResponse {
    /// The resolved priced tokens
    pub resolved_priced_tokens: ByChainTypeAndId<HashMap<ChainScopedAddress, PricedToken>>,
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
    State(call_context): State<Arc<CallContext>>,
    Path(user): Path<Address>,
) -> Result<Json<ReimbursementsResponse>, ApiError> {
    let mut futures = FuturesUnordered::<_>::new();
    for (context_chain_type, chains) in call_context.chain_context.iter() {
        for chain_id in chains.keys() {
            let context_chain_type = *context_chain_type;
            let chain_id = *chain_id;
            let resolver = call_context.resolver.clone();
            futures.push(async move {
                let owners = HashSet::from([user]);
                resolver
                    .resolve_campaign_ids_by_owners_in_chain(context_chain_type, chain_id, owners)
                    .await
                    .map(move |entries| {
                        entries
                            .into_values()
                            .flatten()
                            .map(move |id| (context_chain_type, chain_id, id))
                            .collect::<Vec<_>>()
                    })
                    .map_err(move |err| {
                        anyhow::anyhow!(
                            "Could not resolve campaign ids by owner in chain with type {context_chain_type} and id {chain_id}: {err:?}"
                        )
                    })
            });
        }
    }

    let mut tuples = vec![];
    while let Some(result) = futures.next().await {
        match result {
            Ok(res) => {
                tuples.extend(res);
            }
            Err(err) => {
                tracing::warn!("Could not fetch campaign ids owned by {user}: {err:?}")
            }
        }
    }

    let reimbursements = call_context
        .db
        .get_reimbursements(tuples)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not get reimbursements for user {user} from the database"),
            cause: Some(cause),
        })?;

    let reimbursements = reimbursements
        .into_iter()
        .filter(|claim| {
            call_context
                .chain_context
                .get(&claim.chain_type)
                .is_some_and(|by_chain_type| by_chain_type.contains_key(&claim.chain_id))
        })
        .collect();

    let processed = process_claims(reimbursements, call_context.resolver.clone())
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("Could not process reimbursements for user {user}"),
            cause: Some(cause),
        })?;

    Ok(Json(ReimbursementsResponse {
        resolved_priced_tokens: processed.resolved_priced_tokens,
        reimbursements: processed.claims,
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

    let reward_token_addresses_selector = claims.iter().fold(
        HashMap::new(),
        |mut acc: ByChainTypeAndId<HashSet<Address>>, claim| {
            acc.entry(claim.chain_type)
                .or_default()
                .entry(claim.chain_id)
                .or_default()
                .insert(claim.asset);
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
                format!(
                    "Could not find resolved reward tokens for chain type {chain_type} and id {chain_id}"
                )
            })?
            .contains_key(&claim.asset)
        {
            anyhow::bail!(
                "Could not find resolved reward token with address {} for chain with type {} and id {}",
                claim.asset,
                chain_type,
                chain_id
            )
        }

        processed_claims.push(ProcessedClaim {
            chain_type,
            chain_id,
            campaign_id: ChainScopedB256::new(chain_type, claim.campaign_id),
            token: ChainScopedAddress::new(chain_type, claim.asset),
            amount: claim.amount.into(),
            proof: claim.proof,
        });
    }

    let resolved_priced_tokens = resolved_priced_tokens_by_chain
        .into_iter()
        .map(|(chain_type, by_chain_id)| {
            let by_chain_id = by_chain_id
                .into_iter()
                .map(|(chain_id, tokens)| {
                    let tokens = tokens
                        .into_iter()
                        .map(|(address, token)| {
                            (ChainScopedAddress::new(chain_type, address), token)
                        })
                        .collect();
                    (chain_id, tokens)
                })
                .collect();
            (chain_type, by_chain_id)
        })
        .collect();

    Ok(ClaimsResponse {
        resolved_priced_tokens,
        claims: processed_claims,
    })
}
