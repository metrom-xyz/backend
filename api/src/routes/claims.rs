use metrom_commons::{Address, BigUint, Bytes32};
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
    pub token: Address,
    pub amount: BigUint,
    pub proof: Vec<Bytes32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignClaims {
    pub campaign_id: Bytes32,
    pub claims: Vec<ProcessedClaim>,
}

pub type Response = Vec<CampaignClaims>;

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

    let mut response: Response = vec![];
    for (merkle_tree, claims) in claims_data.into_iter() {
        let mut processed_claims = vec![];
        for claim in claims.into_iter() {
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
                token: claim.token,
                amount: claim.amount,
                proof,
            });
        }

        response.push(CampaignClaims {
            campaign_id: merkle_tree.campaign_id,
            claims: processed_claims,
        })
    }

    Ok(Box::new(warp::reply::json(&response)))
}
