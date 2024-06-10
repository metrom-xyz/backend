use std::collections::HashSet;

use metrom_commons::{
    traits::Zero,
    types::{Address, BigUint, Bytes32},
};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{db::MetromDb, types::CallContext};

#[derive(Deserialize)]
pub struct GetClaimsQuery {
    pub address: Address,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedClaim {
    pub campaign_id: Bytes32,
    pub remaining: BigUint,
    pub token: Address,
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
    let claims_data = match call_context
        .db
        .get_claims_data_in_chain_by_address(&call_context.chain.id, &query.address)
        .await
    {
        Ok(data) => data,
        Err(err) => {
            tracing::error!("Could not fetch claims data from the database: {:?}", err);
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        }
    };

    let mut bundles = HashSet::new();
    for (_, claims) in claims_data.iter() {
        for claim in claims.iter() {
            bundles.insert((claim.campaign_id.clone(), query.address));
        }
    }

    let mut claimed = match call_context
        .metrom_subgraph_client
        .fetch_claimed_rewards_by_campaign_and_account(bundles)
        .await
    {
        Ok(data) => data,
        Err(err) => {
            tracing::error!("Could not fetch claims data from the subgraph: {:?}", err);
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        }
    };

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

            let proof = match merkle_tree.data.proof(&claim) {
                Ok(proof) => proof,
                Err(err) => {
                    tracing::error!("Could not generate Merkle proof for claim: {:?}", err);
                    return Ok(Box::new(warp::reply::with_status(
                        warp::reply::reply(),
                        warp::http::StatusCode::INTERNAL_SERVER_ERROR,
                    )));
                }
            };

            processed_claims.push(ProcessedClaim {
                campaign_id: claim.campaign_id,
                remaining: claim.amount.clone() - already_claimed,
                token: claim.token,
                amount: claim.amount,
                proof,
            });
        }
    }

    Ok(Box::new(warp::reply::json(&CampaignClaims {
        claims: processed_claims,
    })))
}
