use std::collections::HashSet;

use metrom_commons::types::{Address, BigUint, Bytes32, GenericRejection};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    subgraph::ActivityPayload as SubgraphActivityPayload,
    types::{CallContext, Token},
    utils::humanize_token_amount,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetActivityQuery {
    pub chain_id: BigUint,
    pub address: Address,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transaction {
    pub hash: Bytes32,
    pub timestamp: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]

pub struct ClaimReward {
    pub token: Token,
    pub amount: f64,
    pub receiver: Address,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[serde(tag = "type")]
pub enum ActivityPayload {
    ClaimReward(ClaimReward),
    CreateCampaign { id: Bytes32 },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]

pub struct Activity {
    pub transaction: Transaction,
    pub payload: ActivityPayload,
}

pub async fn get_activity(
    call_context: CallContext,
    query: GetActivityQuery,
) -> Result<impl Reply, Rejection> {
    let subgraph_client = call_context
        .metrom_subgraph_clients
        .get(&query.chain_id)
        .ok_or_else(|| {
            tracing::error!(
                "Could not find Metrom subgraph client for chain id {}",
                query.chain_id
            );
            warp::reject::custom(GenericRejection)
        })?;

    let mut raw_activities = subgraph_client
        .fetch_activity(query.address)
        .await
        .map_err(|err| {
            tracing::error!(
                "Could not fetch activity from subgraph for address {} in chain id {}: {:?}",
                query.address,
                query.chain_id,
                err
            );
            warp::reject::custom(GenericRejection)
        })?;

    // reduce vec to unique token addresses and campaign ids so that
    // data can be fetched from the database
    let token_addresses =
        raw_activities
            .iter()
            .fold(HashSet::new(), |mut token_addresses, raw_activity| {
                if let SubgraphActivityPayload::ClaimReward(claim_reward) = &raw_activity.payload {
                    token_addresses.insert(claim_reward.token_address);
                }
                token_addresses
            });

    let unpriced_token_infos = call_context
        .db
        .get_unpriced_token_infos(&query.chain_id, token_addresses)
        .await
        .map_err(|err| {
            tracing::error!(
                "Could not fetch unpriced token infos from database in chain id {}: {:?}",
                query.chain_id,
                err
            );
            warp::reject::custom(GenericRejection)
        })?;

    // sort activities by timestamp + log index desc
    // (this info is encoded in the activity's id)
    raw_activities.sort_by_key(|activity| activity.id.clone());

    let mut activity = vec![];
    for raw_activity in raw_activities.into_iter() {
        activity.push(Activity {
            transaction: Transaction {
                hash: raw_activity.transaction.hash,
                timestamp: raw_activity.transaction.timestamp.and_utc().timestamp() as u32,
            },
            payload: match raw_activity.payload {
                SubgraphActivityPayload::ClaimReward(claim_reward) => {
                    let token = unpriced_token_infos
                        .get(&claim_reward.token_address)
                        .ok_or_else(|| {
                            tracing::error!(
                                "Could not find unpriced token info by address {} in map",
                                claim_reward.token_address,
                            );
                            warp::reject::custom(GenericRejection)
                        })?
                        .clone();

                    let amount = humanize_token_amount(claim_reward.amount, token.decimals)
                        .map_err(|err| {
                            tracing::error!("Could not humanize claimed reward amount: {:?}", err);
                            warp::reject::custom(GenericRejection)
                        })?;

                    ActivityPayload::ClaimReward(ClaimReward {
                        token,
                        amount,
                        receiver: claim_reward.receiver,
                    })
                }
                SubgraphActivityPayload::CreateCampaign(campaign_id) => {
                    ActivityPayload::CreateCampaign { id: campaign_id }
                }
            },
        })
    }

    Ok(warp::reply::json(&activity))
}
