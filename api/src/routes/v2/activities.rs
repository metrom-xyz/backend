use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::B256;
use chrono::DateTime;
use metrom_commons::{
    api_error,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType, serde::SerdeU256},
    unwrap_or_api_error,
};
use metrom_data_sources::traits::metrom::{
    ActivitiesPayload as DataSourceActivitiesPayload, ActivityTransactionId,
};
use metrom_resolver_client::Token;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Reply, reject::Rejection};

use crate::{constants::ACTIVITIES_MAX_TIME_RANGE_SECONDS, types::call_context::CallContext};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Query {
    /// From when to fetch the activities (UNIX epoch timestamp).
    pub from: i32,
    /// Until when to fetch the activities (UNIX epoch timestamp).
    pub to: i32,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum TransactionId {
    Hash(B256),
    Numeric(SerdeU256),
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Transaction {
    #[schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001")]
    /// The transaction's hash
    pub id: TransactionId,
    /// The transaction's timestamp
    pub timestamp: i32,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ClaimReward {
    /// The claimed token
    pub token: Address,
    #[schema(value_type = String, example = "100000000000000")]
    /// The claimed amount
    pub amount: SerdeU256,
    /// The claim receiver
    pub receiver: Address,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum ActivitiesPayload {
    #[serde(rename_all = "camelCase")]
    ClaimReward(ClaimReward),
    #[serde(rename_all = "camelCase")]
    CreateCampaign {
        #[schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001")]
        /// The created camaign id
        id: B256,
    },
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
    #[schema(value_type = HashMap<String, Token>)]
    /// The resolved tokens
    pub resolved_tokens: HashMap<Address, Token>,
    /// The activities
    pub activities: Vec<Activity>,
}

/// Gets user activities.
///
/// Given a chain type, chain id and an user address, gets all the user activities on Metrom in the
/// target chain, in the target time interval.
#[utoipa::path(
    get,
    operation_id = "get-activities-v2",
    path = "/activities/{chainType}/{chainId}/{user}",
    tag = "Activities",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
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
    chain_type: ChainType,
    chain_id: i32,
    user: Address,
    query: Query,
) -> Result<impl Reply, Rejection> {
    if query.to <= query.from {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid range: to ({}) comes before or is the same as from ({})",
            query.to,
            query.from
        );
    }

    let range = query.to - query.from;
    if range > ACTIVITIES_MAX_TIME_RANGE_SECONDS {
        api_error!(
            StatusCode::BAD_REQUEST,
            "The provided time range is {range} seconds, but {ACTIVITIES_MAX_TIME_RANGE_SECONDS} is the maximum allowed"
        );
    }

    let chain_context = unwrap_or_api_error!(
        call_context.chain_context_by_type_and_id(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "No chain context for chain with type {chain_type} and id {chain_id}"
    );
    let metrom_data_source = unwrap_or_api_error!(
        chain_context
            .data_sources
            .try_get_metrom(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "No Metrom data source"
    );

    let from = unwrap_or_api_error!(
        DateTime::from_timestamp(query.from as i64, 0),
        StatusCode::BAD_REQUEST,
        "Could not convert {} to timestamp",
        query.from
    )
    .naive_utc();
    let to = unwrap_or_api_error!(
        DateTime::from_timestamp(query.to as i64, 0),
        StatusCode::BAD_REQUEST,
        "Could not convert {} to timestamp",
        query.to
    )
    .naive_utc();

    let mut raw_activities = unwrap_or_api_error!(
        metrom_data_source.fetch_activities(user, from, to).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not fetch activities from the data source in chain with id {chain_id} for user {user}"
    );

    if raw_activities.is_empty() {
        return Ok(warp::reply::json(&Response {
            resolved_tokens: HashMap::new(),
            activities: vec![],
        }));
    }

    let selector = raw_activities.iter().fold(
        HashMap::new(),
        |mut acc: ByChainTypeAndId<HashSet<Address>>, raw_activities| {
            if let DataSourceActivitiesPayload::ClaimReward(claim_reward) = &raw_activities.payload
            {
                acc.entry(chain_type)
                    .or_default()
                    .entry(chain_id)
                    .or_default()
                    .insert(claim_reward.token_address);
            }
            acc
        },
    );

    let mut resolved_tokens = unwrap_or_api_error!(
        call_context
            .resolver
            .resolve_unpriced_tokens(selector)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve unpriced tokens in chain with type {chain_type} and id {chain_id}"
    );

    if resolved_tokens.is_empty() {
        return Ok(warp::reply::json(&Response {
            resolved_tokens: HashMap::new(),
            activities: vec![],
        }));
    }

    let mut resolved_tokens = unwrap_or_api_error!(
        resolved_tokens.remove(&chain_type),
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not find any resolved token in chain with type {chain_type}"
    );
    let resolved_tokens = unwrap_or_api_error!(
        resolved_tokens.remove(&chain_id),
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not find any resolved token in chain with type {chain_type} and id {chain_id}"
    );

    // sort activities by timestamp + log index desc
    // (this info is encoded in the activities's id)
    raw_activities.sort_by(|a, b| b.id.cmp(&a.id));

    let mut activities = vec![];
    for raw_activity in raw_activities.into_iter() {
        activities.push(Activity {
            transaction: Transaction {
                id: match raw_activity.transaction.id {
                    ActivityTransactionId::Hash(value) => TransactionId::Hash(value),
                    ActivityTransactionId::Numeric(value) => TransactionId::Numeric(value.into()),
                },
                timestamp: raw_activity.transaction.timestamp.and_utc().timestamp() as i32,
            },
            payload: match raw_activity.payload {
                DataSourceActivitiesPayload::ClaimReward(claim_reward) => {
                    if !resolved_tokens.contains_key(&claim_reward.token_address) {
                        api_error!(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Could not find resolved unpriced tokens in chain with type {} and id {} with address {}",
                            chain_type,
                            chain_id,
                            claim_reward.token_address
                        );
                    }

                    ActivitiesPayload::ClaimReward(ClaimReward {
                        token: claim_reward.token_address,
                        amount: claim_reward.amount.into(),
                        receiver: claim_reward.receiver,
                    })
                }
                DataSourceActivitiesPayload::CreateCampaign(campaign_id) => {
                    ActivitiesPayload::CreateCampaign {
                        id: campaign_id,
                    }
                }
            },
        })
    }

    Ok(warp::reply::json(&Response {
        resolved_tokens,
        activities,
    }))
}
