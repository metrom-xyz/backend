use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::B256;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use chrono::{DateTime, NaiveDateTime};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use metrom_resolver_commons::{Activity, DataHash, WhitelistedToken};
use reqwest_middleware::reqwest::StatusCode;
use serde::Deserialize;

use crate::types::CallContext;

fn require_metrom_resolver(
    call_context: &CallContext,
    chain_type: ChainType,
    chain_id: i32,
) -> Result<&crate::resolvers::metrom::MetromResolver, ApiError> {
    let chain_context = call_context
        .by_chain_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    chain_context.resolvers.metrom.as_ref().ok_or_else(|| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: format!(
            "No metrom resolver configured for chain with type {chain_type} and id {chain_id}"
        ),
        cause: None,
    })
}

pub async fn resolve_whitelisted_fee_tokens(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id)): Path<(ChainType, i32)>,
) -> Result<Json<Vec<WhitelistedToken>>, ApiError> {
    let resolver = require_metrom_resolver(&call_context, chain_type, chain_id)?;
    let tokens = resolver
        .resolve_whitelisted_fee_tokens()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve whitelisted fee tokens".into(),
            cause: Some(cause),
        })?;
    Ok(Json((*tokens).clone()))
}

pub async fn resolve_whitelisted_reward_tokens(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id)): Path<(ChainType, i32)>,
) -> Result<Json<Vec<WhitelistedToken>>, ApiError> {
    let resolver = require_metrom_resolver(&call_context, chain_type, chain_id)?;
    let tokens = resolver
        .resolve_whitelisted_reward_tokens()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve whitelisted reward tokens".into(),
            cause: Some(cause),
        })?;
    Ok(Json((*tokens).clone()))
}

pub async fn resolve_claim_accounts(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id)): Path<(ChainType, i32)>,
) -> Result<Json<HashSet<Address>>, ApiError> {
    let resolver = require_metrom_resolver(&call_context, chain_type, chain_id)?;
    let accounts = resolver
        .resolve_claim_accounts()
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve claim accounts".into(),
            cause: Some(cause),
        })?;
    Ok(Json((*accounts).clone()))
}

#[derive(Deserialize)]
pub struct TimeRangeQuery {
    pub from: i64,
    pub to: i64,
}

fn parse_range(query: &TimeRangeQuery) -> Result<(NaiveDateTime, NaiveDateTime), ApiError> {
    let from = DateTime::from_timestamp(query.from, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert from={} to timestamp", query.from),
            cause: None,
        })?
        .naive_utc();
    let to = DateTime::from_timestamp(query.to, 0)
        .ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Could not convert to={} to timestamp", query.to),
            cause: None,
        })?
        .naive_utc();
    Ok((from, to))
}

pub async fn resolve_activities(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, user)): Path<(ChainType, i32, Address)>,
    Query(range): Query<TimeRangeQuery>,
) -> Result<Json<Vec<Activity>>, ApiError> {
    let (from, to) = parse_range(&range)?;
    let resolver = require_metrom_resolver(&call_context, chain_type, chain_id)?;
    let activities = resolver
        .resolve_activities(user, from, to)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve activities".into(),
            cause: Some(cause),
        })?;
    Ok(Json((*activities).clone()))
}

pub async fn resolve_data_hashes_in_range(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, campaign_id)): Path<(ChainType, i32, B256)>,
    Query(range): Query<TimeRangeQuery>,
) -> Result<Json<Vec<DataHash>>, ApiError> {
    let (from, to) = parse_range(&range)?;
    let resolver = require_metrom_resolver(&call_context, chain_type, chain_id)?;
    let hashes = resolver
        .resolve_data_hashes_in_range(campaign_id, from, to)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve data hashes".into(),
            cause: Some(cause),
        })?;
    Ok(Json((*hashes).clone()))
}

pub async fn resolve_campaign_ids_by_owners(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<Vec<Address>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<Address, Vec<B256>>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, owners) in chains {
            let resolver = require_metrom_resolver(&call_context, chain_type, chain_id)?;

            futures.push(
                resolver
                    .resolve_campaign_ids_by_owners(owners.into_iter().collect())
                    .map_ok(move |entries| (chain_type, chain_id, entries)),
            );
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<Address, Vec<B256>>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, entries) = result.map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not resolve campaign ids by owners".into(),
            cause: Some(cause),
        })?;
        let bucket = resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default();
        for (owner, ids) in entries {
            bucket.insert(owner, (*ids).clone());
        }
    }

    Ok(Json(resolved))
}
