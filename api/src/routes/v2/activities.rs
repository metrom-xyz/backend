use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{B256, B512};
use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use chrono::DateTime;
use metrom_commons::{
    http::ApiError,
    remove_nested,
    types::{
        ByChainTypeAndId, address::Address, chain_scoped_address::ChainScopedAddress,
        chain_scoped_b256::ChainScopedB256, chain_type::ChainType, serde::SerdeU256,
    },
};
use metrom_resolver_client::{
    ActivitiesPayload as ResolvedActivitiesPayload, ActivityTransactionId, Token,
};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize, Serializer};
use utoipa::{IntoParams, ToSchema};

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
    B256(B256),
    B512(#[serde(serialize_with = "serialize_b512_base58")] B512),
    Numeric(SerdeU256),
}

fn serialize_b512_base58<S: Serializer>(value: &B512, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&bs58::encode(value.as_slice()).into_string())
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
    pub token: ChainScopedAddress,
    #[schema(value_type = String, example = "100000000000000")]
    /// The claimed amount
    pub amount: SerdeU256,
    /// The claim receiver
    pub receiver: ChainScopedAddress,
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
        id: ChainScopedB256,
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
    pub tokens: HashMap<ChainScopedAddress, Token>,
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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, user)): Path<(ChainType, i32, Address)>,
    AxumQuery(query): AxumQuery<Query>,
) -> Result<Json<Response>, ApiError> {
    if query.to <= query.from {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid range: to ({}) comes before or is the same as from ({})",
                query.to, query.from
            ),
            cause: None,
        });
    }

    let range = query.to - query.from;
    if range > ACTIVITIES_MAX_TIME_RANGE_SECONDS {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "The provided time range is {range} seconds, but {ACTIVITIES_MAX_TIME_RANGE_SECONDS} is the maximum allowed"
            ),
            cause: None,
        });
    }

    call_context
        .chain_context_by_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("No chain context for chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    let from = DateTime::from_timestamp(query.from as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert {} to timestamp", query.from),
            cause: None,
        })?
        .naive_utc();
    let to = DateTime::from_timestamp(query.to as i64, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert {} to timestamp", query.to),
            cause: None,
        })?
        .naive_utc();

    let mut raw_activities = call_context
        .resolver
        .resolve_activities_in_chain(chain_type, chain_id, user, from, to)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve activities in chain with id {chain_id} for user {user}"
            ),
            cause: Some(cause.into()),
        })?;

    if raw_activities.is_empty() {
        return Ok(Json(Response {
            tokens: HashMap::new(),
            activities: vec![],
        }));
    }

    let selector = raw_activities.iter().fold(
        HashMap::new(),
        |mut acc: ByChainTypeAndId<HashSet<Address>>, raw_activities| {
            if let ResolvedActivitiesPayload::ClaimReward(claim_reward) = &raw_activities.payload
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

    let mut tokens = call_context
        .resolver
        .resolve_unpriced_tokens(selector)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not resolve unpriced tokens in chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause.into()),
        })?;
    let tokens: HashMap<Address, Token> =
        remove_nested!(tokens, chain_type, chain_id).unwrap_or_default();

    raw_activities.sort_by_key(|b| std::cmp::Reverse(b.transaction.timestamp));

    let mut activities = vec![];
    for raw_activity in raw_activities.into_iter() {
        activities.push(Activity {
            transaction: Transaction {
                id: match raw_activity.transaction.id {
                    ActivityTransactionId::B256(value) => TransactionId::B256(value),
                    ActivityTransactionId::B512(value) => TransactionId::B512(value),
                    ActivityTransactionId::Numeric(value) => TransactionId::Numeric(value.into()),
                },
                timestamp: raw_activity.transaction.timestamp.and_utc().timestamp() as i32,
            },
            payload: match raw_activity.payload {
                ResolvedActivitiesPayload::ClaimReward(claim_reward) => {
                    if !tokens.contains_key(&claim_reward.token_address) {
                        return Err(ApiError {
                            status: StatusCode::INTERNAL_SERVER_ERROR,
                            message: format!(
                                "Could not find resolved unpriced tokens in chain with type {} and id {} with address {}",
                                chain_type, chain_id, claim_reward.token_address
                            ),
                            cause: None,
                        });
                    }

                    ActivitiesPayload::ClaimReward(ClaimReward {
                        token: ChainScopedAddress::new(chain_type, claim_reward.token_address),
                        amount: claim_reward.amount.into(),
                        receiver: ChainScopedAddress::new(chain_type, claim_reward.receiver),
                    })
                }
                ResolvedActivitiesPayload::CreateCampaign(campaign_id) => {
                    ActivitiesPayload::CreateCampaign {
                        id: ChainScopedB256::new(chain_type, campaign_id),
                    }
                }
            },
        })
    }

    let tokens = tokens
        .into_iter()
        .map(|(address, token)| (ChainScopedAddress::new(chain_type, address), token))
        .collect();

    Ok(Json(Response { tokens, activities }))
}
