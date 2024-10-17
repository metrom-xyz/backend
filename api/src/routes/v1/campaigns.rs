use std::{num::ParseFloatError, sync::Arc};

use alloy::primitives::{
    map::{HashMap, HashSet},
    ruint::ToUintError,
    utils::{format_units, UnitsError},
    Address, B256, U256,
};
use chrono::{NaiveDateTime, Utc};
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::{subgraphs::SerdeU256, types::specification::Specification};
use metrom_resolver_client::{PoolWithTvl, PricedToken, ResolveError, ResolverClient};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::try_join;
use warp::{Rejection, Reply};

use crate::{
    db::campaigns::{Campaign, CampaignStatus},
    routes::v1::error::{ApiError, GetCampaignError, GetCampaignsError},
    types::CallContext,
};

const SECONDS_IN_YEAR: f64 = 31536000.0;
const ONE_HUNDRED: f64 = 100.0;

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub status: Option<CampaignStatus>,
    pub owner: Option<Address>,
    pub chain_id: Option<i32>,
    pub amm: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedReward {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub amount: SerdeU256,
    pub remaining: SerdeU256,
    pub usd_price: f64,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedCampaign {
    pub chain_id: i32,
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub created_at: NaiveDateTime,
    pub snapshotted_at: Option<NaiveDateTime>,
    pub pool: PoolWithTvl,
    pub specification: Option<Specification>,
    pub rewards: Vec<ProcessedReward>,
    pub apr: Option<f64>,
}

/// Gets Metrom campaigns.
///
/// Gets all the valid campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    path = "/campaigns",
    tag = "Campaigns",
    params(
        ("chainId" = i32, Query, description = "Optionally filters the campaigns by the chain where they live in."),
        ("status" = CampaignStatus, Query, description = "Optionally filters the campaigns by their status."),
        ("owner" = String, Query, description = "Optionally filters the campaigns by their owner."),
        ("amm" = String, Query, description = "Optionally filters the campaigns by their targeted AMM.")
    ),
    responses(
        (status = 200, description = "A list of Metrom campaigns respecting the given filtering rules.")
    )
)]
pub async fn get_campaigns(
    call_context: Arc<CallContext>,
    query: GetCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    let campaigns = if let Some(owner) = query.owner {
        let mut futures = call_context
            .metrom_subgraph_clients
            .iter()
            .filter(|client| {
                query
                    .chain_id
                    .map(|query_chain_id| query_chain_id == client.chain_id)
                    .unwrap_or(true)
            })
            .map(|subgraph| subgraph.fetch_campaign_ids_by_owner(owner))
            .collect::<FuturesUnordered<_>>();

        let mut chain_id_campaign_id_tuples = vec![];
        while let Some(result) = futures.next().await {
            let (chain_id, campaign_ids) = result.map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(GetCampaignsError::FetchByOwner(
                    owner, err,
                )))
            })?;
            chain_id_campaign_id_tuples.extend(
                campaign_ids
                    .into_iter()
                    .map(|campaign_id| (chain_id, campaign_id)),
            );
        }

        if chain_id_campaign_id_tuples.is_empty() {
            vec![]
        } else {
            call_context
                .db
                .get_campaigns_by_chain_id_and_id(chain_id_campaign_id_tuples)
                .await
                .map_err(|err| {
                    warp::reject::custom(ApiError::GetCampaigns(
                        GetCampaignsError::ReadCampaignsByAddress(owner, err),
                    ))
                })?
        }
    } else {
        call_context
            .db
            .get_campaigns(query.chain_id, query.amm, query.status)
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(GetCampaignsError::ReadCampaigns(
                    err,
                )))
            })?
    };

    if campaigns.is_empty() {
        return Ok(warp::reply::json::<Vec<()>>(&vec![]));
    }

    Ok(warp::reply::json(
        &process_campaigns(campaigns, call_context.resolver.clone())
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(GetCampaignsError::ProcessCampaigns(
                    err,
                )))
            })?,
    ))
}

/// Gets a single Metrom campaign by chain id and id.
///
/// Gets the Metrom campaign that lives on the given chain and has the given id, if any.
#[utoipa::path(
    get,
    path = "/campaigns/{chainId}/{id}",
    tag = "Campaigns",
    params(
        ("chainId" = i32, Path, description = "The id of the chain where the campaign lives on."),
        ("id" = String, Path, description = "The id of the campaign.")
    ),
    responses(
        (status = 200, description = "The campaign that lives on the given chain and has the given id.")
    )
)]
pub async fn get_campaign(
    call_context: Arc<CallContext>,
    chain_id: i32,
    id: B256,
) -> Result<impl Reply, Rejection> {
    let campaign = call_context
        .db
        .get_campaign_by_id(
            chain_id,
            id
        )
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch info for campaign with id {} in chain id {} from the database: {:?}", id, chain_id, err);
            warp::reject::custom(ApiError::GetCampaign(id, chain_id, GetCampaignError::ReadCampaign(err)))
        })?;

    let campaign = process_campaigns(vec![campaign], call_context.resolver.clone())
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetCampaign(
                id,
                chain_id,
                GetCampaignError::ProcessCampaigns(err),
            ))
        })?
        .into_iter()
        .next()
        .ok_or(warp::reject::custom(ApiError::GetCampaign(
            id,
            chain_id,
            GetCampaignError::NoCampaign,
        )))?;

    Ok(warp::reply::json(&campaign))
}

#[derive(Error, Debug)]
pub enum ProcessCampaignsError {
    #[error("Could not resolve reward tokens and targeted pools")]
    Resolve(#[source] ResolveError),
    #[error("Could not find resolved reward tokens for chain with id {0}")]
    NoResolvedRewardTokens(i32),
    #[error("Could not find resolved pools for chain with id {0}")]
    NoResolvedPools(i32),
    #[error("Could not process campaign")]
    ProcessCampaign(#[source] ProcessCampaignError),
}

pub async fn process_campaigns(
    campaigns: Vec<Campaign>,
    resolver: Arc<ResolverClient>,
) -> Result<Vec<ProcessedCampaign>, ProcessCampaignsError> {
    let (reward_token_addresses_by_chain, pool_addresses_by_chain) = campaigns.iter().fold(
        (HashMap::new(), HashMap::new()),
        |mut acc: (
            HashMap<i32, HashSet<Address>>,
            HashMap<i32, HashSet<Address>>,
        ),
         campaign| {
            for reward in campaign.rewards.iter() {
                acc.0
                    .entry(campaign.chain_id)
                    .or_default()
                    .insert(reward.address);
            }
            acc.1
                .entry(campaign.chain_id)
                .or_default()
                .insert(campaign.pool_address);

            acc
        },
    );

    let (resolved_reward_tokens_by_chain, resolved_pools_by_chain) = try_join!(
        resolver.resolve_priced_tokens(reward_token_addresses_by_chain),
        resolver.resolve_pools_with_tvl(pool_addresses_by_chain)
    )
    .map_err(ProcessCampaignsError::Resolve)?;

    let mut processed_campaigns = vec![];
    for campaign in campaigns.into_iter() {
        let chain_id = campaign.chain_id;
        processed_campaigns.push(
            process_campaign(
                campaign,
                resolved_reward_tokens_by_chain
                    .get(&chain_id)
                    .ok_or(ProcessCampaignsError::NoResolvedRewardTokens(chain_id))?,
                resolved_pools_by_chain
                    .get(&chain_id)
                    .ok_or(ProcessCampaignsError::NoResolvedPools(chain_id))?,
            )
            .map_err(ProcessCampaignsError::ProcessCampaign)?,
        );
    }

    Ok(processed_campaigns)
}

#[derive(Error, Debug)]
pub enum ProcessCampaignError {
    #[error("Could not find resolved pool with address {0}")]
    NoResolvedPool(Address),
    #[error("Could not convert full duration {0} to U256")]
    ConvertFullDuration(i64, #[source] ToUintError<U256>),
    #[error("Could not convert full duration {0} to U256")]
    ConvertRemainingDuration(i64, #[source] ToUintError<U256>),
    #[error("Could not find resolved reward token with address {0}")]
    NoResolvedReward(Address),
    #[error("Could not humanize reward amount")]
    HumanizeRewardAmount(#[source] UnitsError),
    #[error("Could not parse humanized reward amount to f64")]
    ParseHumanizedRewardAmount(#[source] ParseFloatError),
}

pub fn process_campaign(
    campaign: Campaign,
    resolved_reward_tokens: &HashMap<Address, PricedToken>,
    resolved_pools: &HashMap<Address, PoolWithTvl>,
) -> Result<ProcessedCampaign, ProcessCampaignError> {
    let resolved_pool = resolved_pools
        .get(&campaign.pool_address)
        .ok_or(ProcessCampaignError::NoResolvedPool(campaign.pool_address))?;

    let now = Utc::now().naive_utc();
    let full_duration = (campaign.to - campaign.from).num_seconds();
    let full_duration: U256 = full_duration
        .try_into()
        .map_err(|err| ProcessCampaignError::ConvertFullDuration(full_duration, err))?;
    let remaining_duration = if now < campaign.from {
        let remaining_duration = (campaign.to - campaign.from).num_seconds();
        remaining_duration.try_into().map_err(|err| {
            ProcessCampaignError::ConvertRemainingDuration(remaining_duration, err)
        })?
    } else if campaign.from <= now && now < campaign.to {
        let remaining_duration = (campaign.to - now).num_seconds();
        remaining_duration.try_into().map_err(|err| {
            ProcessCampaignError::ConvertRemainingDuration(remaining_duration, err)
        })?
    } else {
        U256::ZERO
    };

    let mut rewards_usd_value = 0.0;
    let mut processed_rewards = vec![];
    for reward in campaign.rewards.into_iter() {
        let resolved_reward = resolved_reward_tokens
            .get(&reward.address)
            .ok_or(ProcessCampaignError::NoResolvedReward(reward.address))?;

        let humanized_amount: f64 = format_units(reward.amount, resolved_reward.decimals as u8)
            .map_err(ProcessCampaignError::HumanizeRewardAmount)?
            .parse()
            .map_err(ProcessCampaignError::ParseHumanizedRewardAmount)?;

        rewards_usd_value += humanized_amount * resolved_reward.usd_price;

        processed_rewards.push(ProcessedReward {
            address: reward.address,
            decimals: resolved_reward.decimals,
            symbol: resolved_reward.symbol.clone(),
            name: resolved_reward.name.clone(),
            amount: reward.amount.into(),
            remaining: (reward.amount * remaining_duration / full_duration).into(),
            usd_price: resolved_reward.usd_price,
        });
    }

    let rewards_tvl_ratio = rewards_usd_value / resolved_pool.usd_tvl;

    let apr = if remaining_duration.is_zero() {
        None
    } else {
        let full_duration: f64 = full_duration.into();
        let year_multiplier = SECONDS_IN_YEAR / full_duration;
        let apr = rewards_tvl_ratio * year_multiplier * ONE_HUNDRED;
        if apr > 0.0 {
            Some(apr)
        } else {
            None
        }
    };

    Ok(ProcessedCampaign {
        chain_id: campaign.chain_id,
        id: campaign.id,
        from: campaign.from,
        to: campaign.to,
        created_at: campaign.created_at,
        snapshotted_at: campaign.snapshotted_at,
        pool: resolved_pool.clone(),
        specification: campaign.specification,
        rewards: processed_rewards,
        apr,
    })
}
