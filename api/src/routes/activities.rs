use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{Address, B256};
use chrono::DateTime;
use metrom_commons::subgraphs::SerdeU256;
use metrom_resolver_client::Token;
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    error::{ApiError, GetActivitiesError},
    subgraph::metrom::ActivitiesPayload as SubgraphActivitiesPayload,
    types::CallContext,
};

const MAX_TIME_RANGE_SECONDS: i32 = 60 * 60 * 24 * 7; // 1 week

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Query {
    pub chain_id: i32,
    pub user: Address,
    pub from: i32,
    pub to: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transaction {
    pub hash: B256,
    pub timestamp: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimReward {
    pub token: Token,
    pub amount: SerdeU256,
    pub receiver: Address,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum ActivitiesPayload {
    #[serde(rename_all = "camelCase")]
    ClaimReward(ClaimReward),
    #[serde(rename_all = "camelCase")]
    CreateCampaign { id: B256 },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub transaction: Transaction,
    pub payload: ActivitiesPayload,
}

pub async fn get_activities(
    call_context: Arc<CallContext>,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let subgraph_client = call_context
        .metrom_subgraph_clients
        .iter()
        .find(|client| client.chain_id == query.chain_id)
        .ok_or(warp::reject::custom(ApiError::GetActivities(
            query.user,
            query.chain_id,
            GetActivitiesError::SubgraphClient,
        )))?;

    if query.to <= query.from {
        return Err(warp::reject::custom(ApiError::GetActivities(
            query.user,
            query.chain_id,
            GetActivitiesError::InvalidTimeRange(query.to, query.from),
        )));
    }

    let range = query.to - query.from;
    if range > MAX_TIME_RANGE_SECONDS {
        return Err(warp::reject::custom(ApiError::GetActivities(
            query.user,
            query.chain_id,
            GetActivitiesError::TimeRangeTooLarge(range, MAX_TIME_RANGE_SECONDS),
        )));
    }

    let from = DateTime::from_timestamp(query.from as i64, 0)
        .ok_or(warp::reject::custom(ApiError::GetActivities(
            query.user,
            query.chain_id,
            GetActivitiesError::ConvertTimestamp(query.from),
        )))?
        .naive_utc();
    let to = DateTime::from_timestamp(query.to as i64, 0)
        .ok_or(warp::reject::custom(ApiError::GetActivities(
            query.user,
            query.chain_id,
            GetActivitiesError::ConvertTimestamp(query.to),
        )))?
        .naive_utc();

    let mut raw_activities = subgraph_client
        .fetch_activities(query.user, from, to)
        .await
        .map_err(|err| {
            ApiError::GetActivities(
                query.user,
                query.chain_id,
                GetActivitiesError::FetchActivities(err),
            )
        })?;

    if raw_activities.is_empty() {
        return Ok(warp::reply::json::<Vec<()>>(&vec![]));
    }

    let token_addresses_by_chain = raw_activities.iter().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, raw_activities| {
            if let SubgraphActivitiesPayload::ClaimReward(claim_reward) = &raw_activities.payload {
                acc.entry(query.chain_id)
                    .or_default()
                    .insert(claim_reward.token_address);
            }
            acc
        },
    );

    let resolved_tokens = call_context
        .resolver
        .resolve_tokens(token_addresses_by_chain, false)
        .await
        .map_err(|err| {
            ApiError::GetActivities(
                query.user,
                query.chain_id,
                GetActivitiesError::ResolveTokens(err),
            )
        })?
        .remove(&query.chain_id)
        .ok_or(ApiError::GetActivities(
            query.user,
            query.chain_id,
            GetActivitiesError::MissingResolvedTokens,
        ))?;

    // sort activities by timestamp + log index desc
    // (this info is encoded in the activities's id)
    raw_activities.sort_by(|a, b| b.id.cmp(&a.id));

    let mut activities = vec![];
    for raw_activities in raw_activities.into_iter() {
        activities.push(Activity {
            transaction: Transaction {
                hash: raw_activities.transaction.hash,
                timestamp: raw_activities.transaction.timestamp.and_utc().timestamp() as u32,
            },
            payload: match raw_activities.payload {
                SubgraphActivitiesPayload::ClaimReward(claim_reward) => {
                    let token = resolved_tokens
                        .get(&claim_reward.token_address)
                        .ok_or(ApiError::GetActivities(
                            query.user,
                            query.chain_id,
                            GetActivitiesError::NoUnpricedToken(claim_reward.token_address),
                        ))?
                        .clone();

                    ActivitiesPayload::ClaimReward(ClaimReward {
                        token,
                        amount: claim_reward.amount.into(),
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
