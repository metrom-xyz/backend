use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    routes::v1::error::{ApiError, GetActivitiesError},
    subgraph::metrom::ActivitiesPayload as SubgraphActivitiesPayload,
    types::{CallContext, Token, UtoipaAddress, UtoipaB256, UtoipaU256},
};

const MAX_TIME_RANGE_SECONDS: i32 = 60 * 60 * 24 * 7; // 1 week

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Query {
    /// From when to fetch the activities (UNIX epoch timestamp).
    pub from: i32,
    /// Until when to fetch the activities (UNIX epoch timestamp).
    pub to: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Transaction {
    pub hash: UtoipaB256,
    pub timestamp: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimReward {
    pub token: UtoipaAddress,
    pub amount: UtoipaU256,
    pub receiver: UtoipaAddress,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum ActivitiesPayload {
    #[serde(rename_all = "camelCase")]
    ClaimReward(ClaimReward),
    #[serde(rename_all = "camelCase")]
    CreateCampaign { id: UtoipaB256 },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    pub transaction: Transaction,
    pub payload: ActivitiesPayload,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub resolved_tokens: HashMap<UtoipaAddress, Token>,
    pub activities: Vec<Activity>,
}

/// Gets user activities.
///
/// Given a chain id and an user address, gets all the user activities on Metrom in the
/// target chain, in the target time interval.
#[utoipa::path(
    get,
    path = "/activities/{chainId}/{user}",
    tag = "Activities",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("user" = String, Path, description = "The address of the targeted user."),
        Query
    ),
    responses(
        (
            status = 200,
            description = "A full list of activities the targeted user has performed on Metrom in the searched time interval.",
            body = Response
        )
    ),
)]
pub async fn get_activities(
    call_context: Arc<CallContext>,
    chain_id: i32,
    user: Address,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let subgraph_client = call_context
        .chain_context
        .iter()
        .find(|(chain_context_chain_id, _)| **chain_context_chain_id == chain_id)
        .ok_or(warp::reject::custom(ApiError::GetActivities(
            user,
            chain_id,
            GetActivitiesError::SubgraphClient,
        )))?
        .1
        .metrom_subgraph_client
        .clone();

    if query.to <= query.from {
        return Err(warp::reject::custom(ApiError::GetActivities(
            user,
            chain_id,
            GetActivitiesError::InvalidTimeRange(query.to, query.from),
        )));
    }

    let range = query.to - query.from;
    if range > MAX_TIME_RANGE_SECONDS {
        return Err(warp::reject::custom(ApiError::GetActivities(
            user,
            chain_id,
            GetActivitiesError::TimeRangeTooLarge(range, MAX_TIME_RANGE_SECONDS),
        )));
    }

    let from = DateTime::from_timestamp(query.from as i64, 0)
        .ok_or(warp::reject::custom(ApiError::GetActivities(
            user,
            chain_id,
            GetActivitiesError::ConvertTimestamp(query.from),
        )))?
        .naive_utc();
    let to = DateTime::from_timestamp(query.to as i64, 0)
        .ok_or(warp::reject::custom(ApiError::GetActivities(
            user,
            chain_id,
            GetActivitiesError::ConvertTimestamp(query.to),
        )))?
        .naive_utc();

    let mut raw_activities = subgraph_client
        .fetch_activities(user, from, to)
        .await
        .map_err(|err| {
            ApiError::GetActivities(user, chain_id, GetActivitiesError::FetchActivities(err))
        })?;

    if raw_activities.is_empty() {
        return Ok(warp::reply::json(&Response {
            resolved_tokens: HashMap::new(),
            activities: vec![],
        }));
    }

    let token_addresses_by_chain = raw_activities.iter().fold(
        HashMap::new(),
        |mut acc: HashMap<i32, HashSet<Address>>, raw_activities| {
            if let SubgraphActivitiesPayload::ClaimReward(claim_reward) = &raw_activities.payload {
                acc.entry(chain_id)
                    .or_default()
                    .insert(claim_reward.token_address);
            }
            acc
        },
    );

    let mut resolved_tokens_by_chain = call_context
        .resolver
        .resolve_unpriced_tokens(token_addresses_by_chain)
        .await
        .map_err(|err| {
            ApiError::GetActivities(user, chain_id, GetActivitiesError::ResolveTokens(err))
        })?;

    if resolved_tokens_by_chain.is_empty() {
        return Ok(warp::reply::json(&Response {
            resolved_tokens: HashMap::new(),
            activities: vec![],
        }));
    }

    let resolved_tokens_in_chain =
        resolved_tokens_by_chain
            .remove(&chain_id)
            .ok_or(ApiError::GetActivities(
                user,
                chain_id,
                GetActivitiesError::NoResolvedTokens,
            ))?;

    // sort activities by timestamp + log index desc
    // (this info is encoded in the activities's id)
    raw_activities.sort_by(|a, b| b.id.cmp(&a.id));

    let mut activities = vec![];
    for raw_activities in raw_activities.into_iter() {
        activities.push(Activity {
            transaction: Transaction {
                hash: raw_activities.transaction.hash.into(),
                timestamp: raw_activities.transaction.timestamp.and_utc().timestamp() as i32,
            },
            payload: match raw_activities.payload {
                SubgraphActivitiesPayload::ClaimReward(claim_reward) => {
                    if !resolved_tokens_in_chain.contains_key(&claim_reward.token_address) {
                        return Err(warp::reject::custom(ApiError::GetActivities(
                            user,
                            chain_id,
                            GetActivitiesError::NoUnpricedToken(claim_reward.token_address),
                        )));
                    }

                    ActivitiesPayload::ClaimReward(ClaimReward {
                        token: claim_reward.token_address.into(),
                        amount: claim_reward.amount.into(),
                        receiver: claim_reward.receiver.into(),
                    })
                }
                SubgraphActivitiesPayload::CreateCampaign(campaign_id) => {
                    ActivitiesPayload::CreateCampaign {
                        id: campaign_id.into(),
                    }
                }
            },
        })
    }

    Ok(warp::reply::json(&Response {
        resolved_tokens: resolved_tokens_in_chain
            .into_iter()
            .map(|(address, token)| {
                (
                    UtoipaAddress(address),
                    Token {
                        decimals: token.decimals,
                        symbol: token.symbol,
                        name: token.name,
                    },
                )
            })
            .collect(),
        activities,
    }))
}
