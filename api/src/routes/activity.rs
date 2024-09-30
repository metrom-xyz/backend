use std::collections::HashSet;

use metrom_commons::types::{Address, BigUint, Bytes32};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    error::{ApiError, GetActivitiesError},
    subgraph::ActivitiesPayload as SubgraphActivitiesPayload,
    types::{CallContext, Token},
};

const MAX_TIME_RANGE_SECONDS: i32 = 60 * 60 * 60 * 24 * 7; // 1 week

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetActivitiesQuery {
    pub chain_id: BigUint,
    pub address: Address,
    pub from: i32,
    pub to: i32,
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
    pub amount: BigUint,
    pub receiver: Address,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum ActivitiesPayload {
    #[serde(rename_all = "camelCase")]
    ClaimReward(ClaimReward),
    #[serde(rename_all = "camelCase")]
    CreateCampaign { id: Bytes32 },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activities {
    pub transaction: Transaction,
    pub payload: ActivitiesPayload,
}

pub async fn get_activities(
    call_context: CallContext,
    query: GetActivitiesQuery,
) -> Result<impl Reply, Rejection> {
    let subgraph_client = call_context
        .metrom_subgraph_clients
        .get(&query.chain_id)
        .ok_or(warp::reject::custom(ApiError::GetActivities(
            query.address,
            query.chain_id.clone(),
            GetActivitiesError::SubgraphClient,
        )))?;

    if query.to <= query.from {
        return Err(warp::reject::custom(ApiError::GetActivities(
            query.address,
            query.chain_id.clone(),
            GetActivitiesError::InvalidTimeRange(query.to, query.from),
        )));
    }

    let range = query.to - query.from;
    if range > MAX_TIME_RANGE_SECONDS {
        return Err(warp::reject::custom(ApiError::GetActivities(
            query.address,
            query.chain_id.clone(),
            GetActivitiesError::TimeRangeTooLarge(range, MAX_TIME_RANGE_SECONDS),
        )));
    }

    let from: BigUint = query.from.try_into().map_err(|err| {
        warp::reject::custom(ApiError::GetActivities(
            query.address,
            query.chain_id.clone(),
            GetActivitiesError::ConvertTimestamp(err),
        ))
    })?;
    let to: BigUint = query.to.try_into().map_err(|err| {
        warp::reject::custom(ApiError::GetActivities(
            query.address,
            query.chain_id.clone(),
            GetActivitiesError::ConvertTimestamp(err),
        ))
    })?;

    let mut raw_activities = subgraph_client
        .fetch_activities(query.address, from, to)
        .await
        .map_err(|err| {
            ApiError::GetActivities(
                query.address,
                query.chain_id.clone(),
                GetActivitiesError::FetchActivities(err),
            )
        })?;

    // reduce vec to unique token addresses and campaign ids so that
    // data can be fetched from the database
    let token_addresses =
        raw_activities
            .iter()
            .fold(HashSet::new(), |mut token_addresses, raw_activities| {
                if let SubgraphActivitiesPayload::ClaimReward(claim_reward) =
                    &raw_activities.payload
                {
                    token_addresses.insert(claim_reward.token_address);
                }
                token_addresses
            });

    let unpriced_token_infos = call_context
        .db
        .get_unpriced_token_infos(&query.chain_id, token_addresses)
        .await
        .map_err(|err| {
            ApiError::GetActivities(
                query.address,
                query.chain_id.clone(),
                GetActivitiesError::GetUnpricedTokenInfo(err),
            )
        })?;

    // sort activities by timestamp + log index desc
    // (this info is encoded in the activities's id)
    raw_activities.sort_by(|a, b| b.id.cmp(&a.id));

    let mut activities = vec![];
    for raw_activities in raw_activities.into_iter() {
        activities.push(Activities {
            transaction: Transaction {
                hash: raw_activities.transaction.hash,
                timestamp: raw_activities.transaction.timestamp.and_utc().timestamp() as u32,
            },
            payload: match raw_activities.payload {
                SubgraphActivitiesPayload::ClaimReward(claim_reward) => {
                    let token = unpriced_token_infos
                        .get(&claim_reward.token_address)
                        .ok_or(ApiError::GetActivities(
                            query.address,
                            query.chain_id.clone(),
                            GetActivitiesError::NoUnpricedTokenInfo,
                        ))?
                        .clone();

                    ActivitiesPayload::ClaimReward(ClaimReward {
                        token,
                        amount: claim_reward.amount,
                        receiver: claim_reward.receiver,
                    })
                }
                SubgraphActivitiesPayload::CreateCampaign(campaign_id) => {
                    ActivitiesPayload::CreateCampaign { id: campaign_id }
                }
            },
        })
    }

    Ok(warp::reply::json(&activities))
}
