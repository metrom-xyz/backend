use std::collections::HashSet;

use metrom_commons::{
    traits::Zero,
    types::{Address, BigUint, Bytes32},
};
use serde::{Deserialize, Serialize};
use warp::{http::StatusCode, Rejection, Reply};

use crate::{
    db::MetromDb,
    types::{CallContext, Token},
    unwrap_res_or_return_http_response,
};

#[derive(Deserialize)]
pub struct GetClaimsQuery {
    pub address: Address,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedClaim {
    pub campaign_id: Bytes32,
    pub remaining: BigUint,
    pub token: Token,
    pub amount: BigUint,
    pub proof: Vec<Bytes32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignClaims {
    pub claims: Vec<ProcessedClaim>,
}

pub async fn get_claims(
    call_context: CallContext,
    query: GetClaimsQuery,
) -> Result<Box<dyn Reply>, Rejection> {
    let claims_data = unwrap_res_or_return_http_response!(
        call_context
            .db
            .get_claims_data_in_chain_by_address(&query.address)
            .await,
        "Could not fetch claims data from the database",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    // TODO: the claimed and tokens queries below could be condensed into one,
    // saving one http roundtrip

    let mut campaign_ids = HashSet::new();
    let mut token_addresses = HashSet::new();
    for (_, claims) in claims_data.iter() {
        for claim in claims.iter() {
            campaign_ids.insert(claim.campaign_id.clone());
            token_addresses.insert(claim.token);
        }
    }
    let tokens = unwrap_res_or_return_http_response!(
        call_context
            .metrom_subgraph_client
            .fetch_erc20_tokens(token_addresses)
            .await,
        "Could not fetch claims ERC20 token data from the subgraph",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let mut claimed = unwrap_res_or_return_http_response!(
        call_context
            .metrom_subgraph_client
            .fetch_campaigns_claimed_rewards(campaign_ids, query.address)
            .await,
        "Could not fetch claimed token amounts data from the subgraph",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let mut processed_claims = vec![];
    for (merkle_tree, claims) in claims_data.into_iter() {
        let already_claimed_by_campaign = claimed.entry(merkle_tree.campaign_id).or_default();
        for claim in claims.into_iter() {
            let already_claimed = if let Some(already_claimed_by_reward) =
                already_claimed_by_campaign.remove(&claim.token)
            {
                already_claimed_by_reward
            } else {
                BigUint::zero()
            };

            let token = if let Some(token) = tokens.get(&claim.token) {
                token.clone()
            } else {
                tracing::error!(
                    "Could not find ERC20 token data for address {}",
                    claim.token
                );
                return Ok(Box::new(warp::reply::with_status(
                    warp::reply::reply(),
                    StatusCode::INTERNAL_SERVER_ERROR,
                )));
            };

            let proof = unwrap_res_or_return_http_response!(
                merkle_tree.data.proof(&claim),
                "Could not generate Merkle proof for claim",
                StatusCode::INTERNAL_SERVER_ERROR
            );

            processed_claims.push(ProcessedClaim {
                campaign_id: claim.campaign_id,
                remaining: claim.amount.clone() - already_claimed,
                token,
                amount: claim.amount,
                proof,
            });
        }
    }

    Ok(Box::new(warp::reply::json(&CampaignClaims {
        claims: processed_claims,
    })))
}
