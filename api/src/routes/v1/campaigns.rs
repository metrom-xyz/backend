use std::{
    collections::{HashMap, HashSet},
    num::ParseFloatError,
    sync::Arc,
};

use alloy::primitives::{
    ruint::{self, FromUintError, ToUintError},
    utils::{format_units, UnitsError},
    Address, B256, U256,
};
use chrono::Utc;
use futures::{stream::FuturesUnordered, StreamExt, TryFutureExt};
use metrom_commons::{subgraphs::SerdeU256, types::specification::KpiGoal};
use metrom_resolver_client::{
    AmmPoolWithTvl as ResolverAmmPoolWithTvl, LiquityV2Collateral,
    PricedToken as ResolverPricedToken, ResolveError,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::try_join;
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    db::campaigns::{
        Campaign, CampaignDistributables, CampaignStatus, CampaignTarget,
        SpecificationWithKpiMeasurement,
    },
    routes::v1::error::{ApiError, GetCampaignError, GetCampaignsError},
    subgraph::concentrated_liquidity_amm::{ActiveTick, FetchActiveTickAndLiquidityInRangeError},
    types::{AmmPool, CallContext, PricedToken, Token, UtoipaAddress, UtoipaB256, UtoipaU256},
};

const SECONDS_IN_YEAR: f64 = 31536000.0;
const ONE_HUNDRED: f64 = 100.0;
const ONE_MILLION: U256 = ruint::uint!(1_000_000_U256);

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetCampaignsQuery {
    /// Optionally filters the campaigns by their status.
    #[param(inline)]
    pub status: Option<CampaignStatus>,
    /// Optionally filters the campaigns by their owner.
    pub owner: Option<UtoipaAddress>,
    /// Optionally filters the campaigns by the chain where they live in.
    pub chain_id: Option<i32>,
    /// Optionally filters the campaigns by their targeted dex.
    pub dex: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedReward {
    pub token: UtoipaAddress,
    pub amount: UtoipaU256,
    pub remaining: UtoipaU256,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum ProcessedCampaignTargetPayload {
    #[serde(rename_all = "camelCase")]
    AmmPoolLiquidity { pool_address: UtoipaAddress },
    #[serde(rename_all = "camelCase")]
    LiquityV2Debt {
        brand: String,
        collateral: UtoipaAddress,
    },
    #[serde(rename_all = "camelCase")]
    LiquityV2StabilityPool {
        brand: String,
        collateral: UtoipaAddress,
    },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedCampaignTarget {
    chain_id: i32,
    #[serde(flatten)]
    payload: ProcessedCampaignTargetPayload,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum ProcessedCampaignDistributables {
    #[serde(rename_all = "camelCase")]
    Tokens { list: Vec<ProcessedReward> },
    #[serde(rename_all = "camelCase")]
    Points { amount: UtoipaU256 },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedCampaign {
    chain_id: i32,
    id: UtoipaB256,
    from: i32,
    to: i32,
    created_at: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    snapshotted_at: Option<i32>,
    target: ProcessedCampaignTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    specification: Option<SpecificationWithKpiMeasurement>,
    distributables: ProcessedCampaignDistributables,
    #[serde(skip_serializing_if = "Option::is_none")]
    apr: Option<f64>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignsResponse {
    resolved_tokens: HashMap<i32, HashMap<UtoipaAddress, Token>>,
    resolved_priced_tokens: HashMap<i32, HashMap<UtoipaAddress, PricedToken>>,
    resolved_amm_pools: HashMap<i32, HashMap<UtoipaAddress, AmmPool>>,
    campaigns: Vec<ProcessedCampaign>,
}

/// Gets Metrom campaigns.
///
/// Gets all the valid campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    path = "/campaigns",
    tag = "Campaigns",
    params(GetCampaignsQuery),
    responses(
        (status = 200, description = "A list of Metrom campaigns respecting the given filtering rules.", body = CampaignsResponse)
    )
)]
pub async fn get_campaigns(
    call_context: Arc<CallContext>,
    query: GetCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    let campaigns = if let Some(owner) = query.owner {
        let mut futures = call_context
            .chain_context
            .iter()
            .filter(|(chain_id, _)| {
                query
                    .chain_id
                    .is_none_or(|query_chain_id| query_chain_id == **chain_id)
            })
            .map(|(_, chain_context)| {
                chain_context
                    .metrom_subgraph_client
                    .fetch_campaign_ids_by_owner(owner.0)
            })
            .collect::<FuturesUnordered<_>>();

        let mut chain_id_campaign_id_tuples = vec![];
        while let Some(result) = futures.next().await {
            let (chain_id, campaign_ids) = result.map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(GetCampaignsError::FetchByOwner(
                    owner.0, err,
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
                        GetCampaignsError::ReadCampaignsByAddress(owner.0, err),
                    ))
                })?
        }
    } else {
        call_context
            .db
            .get_campaigns(query.chain_id, query.dex, query.status)
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(GetCampaignsError::ReadCampaigns(
                    err,
                )))
            })?
    };

    if campaigns.is_empty() {
        return Ok(warp::reply::json(&CampaignsResponse {
            resolved_tokens: HashMap::new(),
            resolved_priced_tokens: HashMap::new(),
            resolved_amm_pools: HashMap::new(),
            campaigns: vec![],
        }));
    }

    Ok(warp::reply::json(
        &process_campaigns(campaigns, call_context.clone())
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(GetCampaignsError::ProcessCampaigns(
                    err,
                )))
            })?,
    ))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignResponse {
    resolved_tokens: HashMap<i32, HashMap<UtoipaAddress, Token>>,
    resolved_priced_tokens: HashMap<i32, HashMap<UtoipaAddress, PricedToken>>,
    resolved_amm_pools: HashMap<i32, HashMap<UtoipaAddress, AmmPool>>,
    campaign: ProcessedCampaign,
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
        (status = 200, description = "The campaign that lives on the given chain and has the given id.", body = CampaignResponse)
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

    let mut response = process_campaigns(vec![campaign], call_context.clone())
        .await
        .map_err(|err| {
            warp::reject::custom(ApiError::GetCampaign(
                id,
                chain_id,
                GetCampaignError::ProcessCampaigns(err),
            ))
        })?;

    if response.campaigns.len() != 1 {
        return Err(warp::reject::custom(ApiError::GetCampaign(
            id,
            chain_id,
            GetCampaignError::NoCampaign,
        )));
    }

    Ok(warp::reply::json(&CampaignResponse {
        resolved_tokens: response.resolved_tokens,
        resolved_priced_tokens: response.resolved_priced_tokens,
        resolved_amm_pools: response.resolved_amm_pools,
        campaign: response.campaigns.pop().unwrap(),
    }))
}

#[derive(PartialEq, Eq, Hash)]
struct AmmPoolWithRange {
    pool_address: Address,
    dex: String,
    from: i32,
    to: i32,
}

#[derive(Error, Debug)]
pub enum ProcessCampaignsError {
    #[error("Could not resolve reward tokens and targeted pools")]
    Resolve(#[source] ResolveError),
    #[error("Could not resolve active tick and liquidity in range")]
    ResolveLiquidityInRange(#[source] ResolveActiveTickAndLiquidityInRangeError),
    #[error("Could not process campaign")]
    ProcessCampaign(#[source] ProcessCampaignError),
}

pub async fn process_campaigns(
    campaigns: Vec<Campaign>,
    call_context: Arc<CallContext>,
) -> Result<CampaignsResponse, ProcessCampaignsError> {
    struct Accumulator {
        token_addresses_by_chain: HashMap<i32, HashSet<Address>>,
        priced_token_addresses_by_chain: HashMap<i32, HashSet<Address>>,
        pool_addresses_without_tvl_by_chain: HashMap<i32, HashSet<Address>>,
        pool_addresses_with_tvl_by_chain: HashMap<i32, HashSet<Address>>,
        pools_with_range_goal_by_chain: HashMap<i32, HashSet<AmmPoolWithRange>>,
        liquity_v2_collaterals_brands_by_chain: HashMap<i32, HashSet<String>>,
    }

    let Accumulator {
        token_addresses_by_chain,
        priced_token_addresses_by_chain,
        pool_addresses_without_tvl_by_chain,
        pool_addresses_with_tvl_by_chain,
        pools_with_range_goal_by_chain,
        liquity_v2_collaterals_brands_by_chain,
    } = campaigns.iter().fold(
        Accumulator {
            token_addresses_by_chain: HashMap::new(),
            priced_token_addresses_by_chain: HashMap::new(),
            pool_addresses_without_tvl_by_chain: HashMap::new(),
            pool_addresses_with_tvl_by_chain: HashMap::new(),
            pools_with_range_goal_by_chain: HashMap::new(),
            liquity_v2_collaterals_brands_by_chain: HashMap::new(),
        },
        |mut acc: Accumulator, campaign| {
            let campaign_ended = campaign.ended();

            if let CampaignDistributables::Rewards(ref rewards) = campaign.distributables {
                for reward in rewards.iter() {
                    if campaign_ended {
                        acc.token_addresses_by_chain
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(reward.address);
                    } else {
                        acc.priced_token_addresses_by_chain
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(reward.address);
                    }
                }
            }

            match campaign.target {
                CampaignTarget::AmmPoolLiquidity(ref target) => {
                    if campaign_ended {
                        acc.pool_addresses_without_tvl_by_chain
                            // TODO: when cross-chain campaigns are implemented, adjust this
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(target.pool_address);
                    } else {
                        acc.pool_addresses_with_tvl_by_chain
                            // TODO: when cross-chain campaigns are implemented, adjust this
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(target.pool_address);

                        if let Some(price_range) = campaign
                            .specification
                            .as_ref()
                            .and_then(|specification| specification.price_range.as_ref())
                        {
                            acc.pools_with_range_goal_by_chain
                                .entry(campaign.chain_id)
                                .or_default()
                                .insert(AmmPoolWithRange {
                                    pool_address: target.pool_address,
                                    dex: target.dex.clone(),
                                    from: price_range.from,
                                    to: price_range.to,
                                });
                        }
                    }
                }
                CampaignTarget::LiquityV2Debt(ref target)
                | CampaignTarget::LiquityV2StabilityPool(ref target) => {
                    acc.liquity_v2_collaterals_brands_by_chain
                        .entry(campaign.chain_id)
                        .or_default()
                        .insert(target.brand.clone());
                }
            };

            acc
        },
    );

    let (
        resolved_tokens_by_chain,
        mut resolved_priced_tokens_by_chain,
        resolved_amm_pools_without_tvl_by_chain,
        mut resolved_amm_pools_with_tvl_by_chain,
        mut resolved_liquidity_in_range_by_chain,
        mut resolved_all_liquity_v2_collaterals_by_chain,
    ) = try_join!(
        call_context
            .resolver
            .resolve_unpriced_tokens(token_addresses_by_chain)
            .map_err(ProcessCampaignsError::Resolve),
        call_context
            .resolver
            .resolve_priced_tokens(priced_token_addresses_by_chain)
            .map_err(ProcessCampaignsError::Resolve),
        call_context
            .resolver
            .resolve_amm_pools_without_tvl(pool_addresses_without_tvl_by_chain)
            .map_err(ProcessCampaignsError::Resolve),
        call_context
            .resolver
            .resolve_amm_pools_with_tvl(pool_addresses_with_tvl_by_chain)
            .map_err(ProcessCampaignsError::Resolve),
        resolve_active_tick_and_liquidity_in_range(
            call_context.clone(),
            pools_with_range_goal_by_chain,
        )
        .map_err(ProcessCampaignsError::ResolveLiquidityInRange),
        call_context
            .resolver
            .resolve_all_liquity_v2_collaterals(liquity_v2_collaterals_brands_by_chain)
            .map_err(ProcessCampaignsError::Resolve),
    )?;

    for (chain_id, brands) in resolved_all_liquity_v2_collaterals_by_chain.iter() {
        let by_chain_id = resolved_priced_tokens_by_chain
            .entry(*chain_id)
            .or_default();
        for (_, collaterals) in brands.iter() {
            for (address, collateral) in collaterals.iter() {
                by_chain_id.insert(
                    *address,
                    ResolverPricedToken {
                        decimals: collateral.decimals,
                        name: collateral.name.clone(),
                        symbol: collateral.symbol.clone(),
                        usd_price: collateral.usd_price,
                    },
                );
            }
        }
    }

    let mut processed_campaigns = vec![];
    for campaign in campaigns.into_iter() {
        let chain_id = campaign.chain_id;
        processed_campaigns.push(
            process_campaign(
                campaign,
                resolved_priced_tokens_by_chain.entry(chain_id).or_default(),
                resolved_amm_pools_with_tvl_by_chain
                    .entry(chain_id)
                    .or_default(),
                resolved_liquidity_in_range_by_chain
                    .entry(chain_id)
                    .or_default(),
                resolved_all_liquity_v2_collaterals_by_chain
                    .entry(chain_id)
                    .or_default(),
            )
            .map_err(ProcessCampaignsError::ProcessCampaign)?,
        );
    }

    let mut resolved_tokens: HashMap<i32, HashMap<UtoipaAddress, Token>> = HashMap::new();
    for (chain_id, tokens) in resolved_tokens_by_chain.into_iter() {
        let by_chain = resolved_tokens.entry(chain_id).or_default();
        for (token_address, token) in tokens.into_iter() {
            by_chain.insert(
                UtoipaAddress(token_address),
                Token {
                    decimals: token.decimals,
                    symbol: token.symbol,
                    name: token.name,
                },
            );
        }
    }

    let mut resolved_priced_tokens: HashMap<i32, HashMap<UtoipaAddress, PricedToken>> =
        HashMap::new();
    for (chain_id, tokens) in resolved_priced_tokens_by_chain.into_iter() {
        let by_chain = resolved_priced_tokens.entry(chain_id).or_default();
        for (token_address, token) in tokens.into_iter() {
            by_chain.insert(
                UtoipaAddress(token_address),
                PricedToken {
                    decimals: token.decimals,
                    symbol: token.symbol,
                    name: token.name,
                    usd_price: token.usd_price,
                },
            );
        }
    }

    let mut resolved_amm_pools: HashMap<i32, HashMap<UtoipaAddress, AmmPool>> = HashMap::new();
    for (chain_id, pools) in resolved_amm_pools_without_tvl_by_chain.into_iter() {
        let pools_by_chain = resolved_amm_pools.entry(chain_id).or_default();
        let tokens_by_chain = resolved_tokens.entry(chain_id).or_default();
        for (pool_address, pool) in pools.into_iter() {
            for token in pool.tokens.iter() {
                tokens_by_chain.insert(
                    token.address.into(),
                    Token {
                        decimals: token.decimals,
                        name: token.name.clone(),
                        symbol: token.symbol.clone(),
                    },
                );
            }
            pools_by_chain.insert(UtoipaAddress(pool_address), pool.into());
        }
    }

    for (chain_id, pools) in resolved_amm_pools_with_tvl_by_chain.into_iter() {
        let pools_by_chain = resolved_amm_pools.entry(chain_id).or_default();
        let tokens_by_chain = resolved_tokens.entry(chain_id).or_default();
        for (pool_address, pool) in pools.into_iter() {
            for token in pool.tokens.iter() {
                tokens_by_chain.insert(
                    token.address.into(),
                    Token {
                        decimals: token.decimals,
                        name: token.name.clone(),
                        symbol: token.symbol.clone(),
                    },
                );
            }
            pools_by_chain.insert(UtoipaAddress(pool_address), pool.into());
        }
    }

    Ok(CampaignsResponse {
        resolved_tokens,
        resolved_priced_tokens,
        resolved_amm_pools,
        campaigns: processed_campaigns,
    })
}

#[derive(Error, Debug)]
pub enum ProcessCampaignError {
    #[error("Could not process distributables")]
    ProcessDistributables(#[source] ProcessDistributablesError),
    #[error("Could not process APR")]
    ProcessAprError(#[source] ProcessAprError),
}

fn process_campaign(
    campaign: Campaign,
    resolved_priced_tokens: &HashMap<Address, ResolverPricedToken>,
    resolved_amm_pools_with_tvl: &HashMap<Address, ResolverAmmPoolWithTvl>,
    resolved_active_ticks_and_liquidities_in_range: &HashMap<AmmPoolWithRange, (ActiveTick, U256)>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
) -> Result<ProcessedCampaign, ProcessCampaignError> {
    let (distributables, snapshotted_at) =
        process_distributables(&campaign).map_err(ProcessCampaignError::ProcessDistributables)?;
    let apr = if campaign.ended() {
        None
    } else {
        process_apr(
            &campaign,
            resolved_priced_tokens,
            resolved_amm_pools_with_tvl,
            resolved_active_ticks_and_liquidities_in_range,
            resolved_liquity_v2_collaterals,
        )
        .map_err(ProcessCampaignError::ProcessAprError)?
    };

    Ok(ProcessedCampaign {
        chain_id: campaign.chain_id,
        id: campaign.id.into(),
        from: campaign.from,
        to: campaign.to,
        created_at: campaign.created_at,
        snapshotted_at,
        target: process_target(&campaign),
        specification: campaign.specification,
        distributables,
        apr,
    })
}

// TODO: when implementing cross-chain campaigns this should come
// directly from the pool, it won't necessarily be the same as the
// campaign's chain id
fn process_target(campaign: &Campaign) -> ProcessedCampaignTarget {
    match campaign.target {
        CampaignTarget::AmmPoolLiquidity(ref target) => ProcessedCampaignTarget {
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::AmmPoolLiquidity {
                pool_address: target.pool_address.into(),
            },
        },
        CampaignTarget::LiquityV2Debt(ref target) => ProcessedCampaignTarget {
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::LiquityV2Debt {
                brand: target.brand.clone(),
                collateral: target.collateral_address.into(),
            },
        },
        CampaignTarget::LiquityV2StabilityPool(ref target) => ProcessedCampaignTarget {
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::LiquityV2StabilityPool {
                brand: target.brand.clone(),
                collateral: target.collateral_address.into(),
            },
        },
    }
}

#[derive(Error, Debug)]
pub enum ProcessDistributablesError {
    #[error("Could not convert full duration {0} to U256")]
    ConvertFullDuration(i32, #[source] ToUintError<U256>),
    #[error("Could not convert full duration {0} to U256")]
    ConvertRemainingDuration(#[source] ToUintError<U256>),
}

fn process_distributables(
    campaign: &Campaign,
) -> Result<(ProcessedCampaignDistributables, Option<i32>), ProcessDistributablesError> {
    let full_duration = campaign.to - campaign.from;
    let full_duration: U256 = full_duration
        .try_into()
        .map_err(|err| ProcessDistributablesError::ConvertFullDuration(full_duration, err))?;
    let now = Utc::now().timestamp() as i32;
    let remaining_duration: U256 = if now < campaign.from {
        campaign.to - campaign.from
    } else if campaign.from <= now && now < campaign.to {
        campaign.to - now
    } else {
        0
    }
    .try_into()
    .map_err(ProcessDistributablesError::ConvertRemainingDuration)?;

    match campaign.distributables {
        CampaignDistributables::Rewards(ref rewards) => {
            let mut processed_rewards = vec![];
            for reward in rewards.iter() {
                processed_rewards.push(ProcessedReward {
                    token: reward.address.into(),
                    amount: reward.amount.into(),
                    remaining: (reward.amount * remaining_duration / full_duration).into(),
                });
            }

            Ok((
                ProcessedCampaignDistributables::Tokens {
                    list: processed_rewards,
                },
                campaign.snapshotted_at,
            ))
        }
        CampaignDistributables::Points(ref points) => Ok((
            ProcessedCampaignDistributables::Points {
                amount: UtoipaU256(SerdeU256(*points)),
            },
            campaign.updated_at,
        )),
    }
}

#[derive(Error, Debug)]
pub enum ProcessAprError {
    #[error("Could not find resolved reward token with address {0}")]
    NoResolvedReward(i32, Address),
    #[error("Could not process USD TVL")]
    ProcessUsdTvl(#[source] ProcessUsdTvlError),
    #[error("Could not humanize reward amount")]
    HumanizeRewardAmount(#[source] UnitsError),
    #[error("Could not parse humanized reward amount to f64")]
    ParseHumanizedRewardAmount(#[source] ParseFloatError),
}

fn process_apr(
    campaign: &Campaign,
    resolved_priced_tokens: &HashMap<Address, ResolverPricedToken>,
    resolved_amm_pools: &HashMap<Address, ResolverAmmPoolWithTvl>,
    resolved_active_ticks_and_liquidities_in_range: &HashMap<AmmPoolWithRange, (ActiveTick, U256)>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
) -> Result<Option<f64>, ProcessAprError> {
    let apr = match campaign.distributables {
        CampaignDistributables::Rewards(ref rewards) => {
            let mut rewards_usd_value = 0.0;
            for reward in rewards.iter() {
                let resolved_reward = resolved_priced_tokens.get(&reward.address).ok_or(
                    ProcessAprError::NoResolvedReward(campaign.chain_id, reward.address),
                )?;

                let humanized_amount: f64 =
                    format_units(reward.amount, resolved_reward.decimals as u8)
                        .map_err(ProcessAprError::HumanizeRewardAmount)?
                        .parse()
                        .map_err(ProcessAprError::ParseHumanizedRewardAmount)?;

                rewards_usd_value += humanized_amount * resolved_reward.usd_price;
            }

            let usd_tvl = process_usd_tvl(
                campaign,
                resolved_amm_pools,
                resolved_active_ticks_and_liquidities_in_range,
                resolved_liquity_v2_collaterals,
            )
            .map_err(ProcessAprError::ProcessUsdTvl)?;

            if let Some(specification) = &campaign.specification {
                if let Some(kpi) = &specification.kpi {
                    match kpi.goal {
                        KpiGoal::RangePoolTvl {
                            lower_usd_target,
                            upper_usd_target,
                        } => {
                            let total_range = upper_usd_target - lower_usd_target;
                            let reached_range = usd_tvl - lower_usd_target;
                            let goal_reached_percentage = reached_range / total_range;
                            let minimum_payout_percentage =
                                kpi.minimum_payout_percentage.unwrap_or(0.0);
                            let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
                            let kpi_reached_percentage =
                                kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
                            let distributable_percentage =
                                minimum_payout_percentage + kpi_reached_percentage;
                            rewards_usd_value *= distributable_percentage;
                        }
                    }
                }
            }

            let rewards_tvl_ratio = rewards_usd_value / usd_tvl;

            let full_duration: f64 = (campaign.to - campaign.from).into();
            let year_multiplier = SECONDS_IN_YEAR / full_duration;

            Some(rewards_tvl_ratio * year_multiplier * ONE_HUNDRED)
        }
        CampaignDistributables::Points(_) => None,
    };

    Ok(apr)
}

#[derive(Error, Debug)]
pub enum ProcessUsdTvlError {
    #[error("Could not find resolved pool with address {1} in chain with id {0}")]
    NoResolvedPool(i32, Address),
    #[error("Could not convert USD tvl multiplier ratio to f64")]
    ConvertUsdTvlMultiplierRatio(#[source] FromUintError<u64>),
    #[error("Could not find collaterals by Liquity v2 brand {0} in chain with id {1}")]
    NoResolvedCollaterals(String, i32),
    #[error(
        "Could not find collateral by Liquity v2 brand {0} and address {1} in chain with id {2}"
    )]
    NoResolvedCollateral(String, Address, i32),
}

fn process_usd_tvl(
    campaign: &Campaign,
    resolved_amm_pools: &HashMap<Address, ResolverAmmPoolWithTvl>,
    resolved_active_ticks_and_liquidities_in_range: &HashMap<AmmPoolWithRange, (ActiveTick, U256)>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
) -> Result<f64, ProcessUsdTvlError> {
    match campaign.target {
        CampaignTarget::AmmPoolLiquidity(ref target) => {
            let resolved_amm_pool = resolved_amm_pools.get(&target.pool_address).ok_or(
                ProcessUsdTvlError::NoResolvedPool(campaign.chain_id, target.pool_address),
            )?;

            let usd_tvl_multiplier = if let Some(price_range) = campaign
                .specification
                .as_ref()
                .and_then(|specification| specification.price_range.as_ref())
            {
                if let Some((active_tick, range_liquidity)) =
                    resolved_active_ticks_and_liquidities_in_range.get(&AmmPoolWithRange {
                        pool_address: target.pool_address,
                        dex: target.dex.clone(),
                        from: price_range.from,
                        to: price_range.to,
                    })
                {
                    let multiplier: u64 = (range_liquidity * ONE_MILLION / active_tick.liquidity)
                        .try_into()
                        .map_err(ProcessUsdTvlError::ConvertUsdTvlMultiplierRatio)?;

                    (multiplier as f64).min(1_000_000.0) / 1_000_000.0
                } else {
                    1.0
                }
            } else {
                1.0
            };

            Ok(resolved_amm_pool.usd_tvl * usd_tvl_multiplier)
        }
        CampaignTarget::LiquityV2Debt(ref target) => Ok(resolved_liquity_v2_collaterals
            .get(&target.brand)
            .ok_or(ProcessUsdTvlError::NoResolvedCollaterals(
                target.brand.clone(),
                campaign.chain_id,
            ))?
            .get(&target.collateral_address)
            .ok_or(ProcessUsdTvlError::NoResolvedCollateral(
                target.brand.clone(),
                target.collateral_address,
                campaign.chain_id,
            ))?
            .minted_debt),
        CampaignTarget::LiquityV2StabilityPool(ref target) => Ok(resolved_liquity_v2_collaterals
            .get(&target.brand)
            .ok_or(ProcessUsdTvlError::NoResolvedCollaterals(
                target.brand.clone(),
                campaign.chain_id,
            ))?
            .get(&target.collateral_address)
            .ok_or(ProcessUsdTvlError::NoResolvedCollateral(
                target.brand.clone(),
                target.collateral_address,
                campaign.chain_id,
            ))?
            .stability_pool_debt),
    }
}

#[derive(Error, Debug)]
pub enum ResolveActiveTickAndLiquidityInRangeError {
    #[error("Unsupported chain {0}")]
    UnsupportedChain(i32),
    #[error("Unsupported dex {0}")]
    UnsupportedDex(String),
    #[error("Could not fetch active tick and liquidity in range")]
    Fetch(#[source] FetchActiveTickAndLiquidityInRangeError),
}

// TODO: this should probably be moved to the resolver, with some caching
async fn resolve_active_tick_and_liquidity_in_range(
    call_context: Arc<CallContext>,
    filter: HashMap<i32, HashSet<AmmPoolWithRange>>,
) -> Result<
    HashMap<i32, HashMap<AmmPoolWithRange, (ActiveTick, U256)>>,
    ResolveActiveTickAndLiquidityInRangeError,
> {
    let mut futures = FuturesUnordered::new();

    for (chain_id, chain_filter) in filter {
        let chain_context = call_context.chain_context.get(&chain_id).ok_or(
            ResolveActiveTickAndLiquidityInRangeError::UnsupportedChain(chain_id),
        )?;

        for amm_pool_with_range in chain_filter {
            futures.push(
                chain_context
                    .concentrated_liquidity_amm_subgraph_clients
                    .get(&amm_pool_with_range.dex)
                    .ok_or(ResolveActiveTickAndLiquidityInRangeError::UnsupportedDex(
                        amm_pool_with_range.dex,
                    ))?
                    .fetch_active_tick_and_liquidity_in_range(
                        amm_pool_with_range.pool_address,
                        amm_pool_with_range.from,
                        amm_pool_with_range.to,
                    ),
            );
        }
    }

    let mut out: HashMap<i32, HashMap<AmmPoolWithRange, (ActiveTick, U256)>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, dex, pool_address, active_tick_and_liquidity_in_range) =
            result.map_err(ResolveActiveTickAndLiquidityInRangeError::Fetch)?;
        out.entry(chain_id).or_default().insert(
            AmmPoolWithRange {
                pool_address,
                dex,
                from: active_tick_and_liquidity_in_range.1.from,
                to: active_tick_and_liquidity_in_range.1.to,
            },
            (
                active_tick_and_liquidity_in_range.0,
                active_tick_and_liquidity_in_range.1.liquidity,
            ),
        );
    }

    Ok(out)
}
