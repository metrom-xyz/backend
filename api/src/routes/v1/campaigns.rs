use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{Address, B256, U256, utils::format_units};
use anyhow::Context;
use chrono::Utc;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    api_error,
    constants::U256_1_000_000,
    subgraphs::SerdeU256,
    types::{amm_pool_id::AmmPoolId, specification::KpiGoal},
    unwrap_or_api_error,
    utoipa::{UtoipaAddress, UtoipaAmmPoolId, UtoipaB256, UtoipaU256},
};
use metrom_resolver_client::{
    AmmPoolWithTvlAndLiquidity as ResolverAmmPoolWithTvlAndLiquidity, GmxV1Collateral,
    LiquityV2Collateral, PricedToken as ResolverPricedToken,
};
use serde::{Deserialize, Serialize};
use tokio::try_join;
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    constants::MAX_APR,
    db::campaigns::{
        Campaign, CampaignDistributables, CampaignStatus, CampaignTarget,
        SpecificationWithKpiMeasurement,
    },
    types::{AmmPool, CallContext, PricedToken, Token},
};

const SECONDS_IN_YEAR: f64 = 31536000.0;
const ONE_HUNDRED: f64 = 100.0;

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
    AmmPoolLiquidity { pool_id: UtoipaAmmPoolId },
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
    #[serde(rename_all = "camelCase")]
    GmxV1Liquidity {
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
    resolved_amm_pools: HashMap<i32, HashMap<UtoipaAmmPoolId, AmmPool>>,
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
                    .map_ok(|campaigns| (chain_context.chain_id, campaigns))
            })
            .collect::<FuturesUnordered<_>>();

        let mut chain_id_campaign_id_tuples = vec![];
        while let Some(result) = futures.next().await {
            let (chain_id, campaign_ids) =
                unwrap_or_api_error!(result, "Could not fetch campaign ids");
            chain_id_campaign_id_tuples.extend(
                campaign_ids
                    .into_iter()
                    .map(|campaign_id| (chain_id, campaign_id)),
            );
        }

        if chain_id_campaign_id_tuples.is_empty() {
            vec![]
        } else {
            unwrap_or_api_error!(
                call_context
                    .db
                    .get_campaigns_by_chain_id_and_id(chain_id_campaign_id_tuples)
                    .await,
                "Could not get campaigns by chain id and id"
            )
        }
    } else {
        unwrap_or_api_error!(
            call_context
                .db
                .get_campaigns(query.chain_id, query.dex, query.status)
                .await,
            "Could not read campaigns from the database"
        )
    };

    if campaigns.is_empty() {
        return Ok(warp::reply::json(&CampaignsResponse {
            resolved_tokens: HashMap::new(),
            resolved_priced_tokens: HashMap::new(),
            resolved_amm_pools: HashMap::new(),
            campaigns: vec![],
        }));
    }

    Ok(warp::reply::json(&unwrap_or_api_error!(
        process_campaigns(campaigns, call_context.clone()).await,
        "Could not process campaigns"
    )))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignResponse {
    resolved_tokens: HashMap<i32, HashMap<UtoipaAddress, Token>>,
    resolved_priced_tokens: HashMap<i32, HashMap<UtoipaAddress, PricedToken>>,
    resolved_amm_pools: HashMap<i32, HashMap<UtoipaAmmPoolId, AmmPool>>,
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
    let campaign = unwrap_or_api_error!(
        call_context.db.get_campaign_by_id(chain_id, id).await,
        "Could not read campaign with id {} in chain with id {} from the database",
        id,
        chain_id
    );

    let mut response = unwrap_or_api_error!(
        process_campaigns(vec![campaign], call_context.clone()).await,
        "Could not process campaign with id {} in chain id {}",
        id,
        chain_id
    );

    if response.campaigns.len() != 1 {
        return Err(api_error!(
            "Inconsistent number of processed campaigns: {}, expected 1 while getting campaign with id {} in chain with id {}",
            response.campaigns.len(),
            id,
            chain_id
        ));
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
    pool_id: AmmPoolId,
    dex: String,
    from: i32,
    to: i32,
}

pub async fn process_campaigns(
    campaigns: Vec<Campaign>,
    call_context: Arc<CallContext>,
) -> anyhow::Result<CampaignsResponse> {
    struct Accumulator {
        token_addresses_by_chain: HashMap<i32, HashSet<Address>>,
        priced_token_addresses_by_chain: HashMap<i32, HashSet<Address>>,
        pool_ids_without_tvl_by_chain: HashMap<i32, HashSet<AmmPoolId>>,
        pool_ids_with_tvl_by_chain: HashMap<i32, HashSet<AmmPoolId>>,
        pools_with_range_goal_by_chain: HashMap<i32, HashSet<AmmPoolWithRange>>,
        liquity_v2_collaterals_brands_by_chain: HashMap<i32, HashSet<String>>,
        gmx_v1_collaterals_brands_by_chain: HashMap<i32, HashSet<String>>,
        liquidities_by_addresses_by_pool_id: HashMap<i32, HashMap<AmmPoolId, HashSet<Address>>>,
    }

    let Accumulator {
        token_addresses_by_chain,
        priced_token_addresses_by_chain,
        pool_ids_without_tvl_by_chain,
        pool_ids_with_tvl_by_chain,
        pools_with_range_goal_by_chain,
        liquity_v2_collaterals_brands_by_chain,
        gmx_v1_collaterals_brands_by_chain,
        liquidities_by_addresses_by_pool_id,
    } = campaigns.iter().fold(
        Accumulator {
            token_addresses_by_chain: HashMap::new(),
            priced_token_addresses_by_chain: HashMap::new(),
            pool_ids_without_tvl_by_chain: HashMap::new(),
            pool_ids_with_tvl_by_chain: HashMap::new(),
            pools_with_range_goal_by_chain: HashMap::new(),
            liquity_v2_collaterals_brands_by_chain: HashMap::new(),
            gmx_v1_collaterals_brands_by_chain: HashMap::new(),
            liquidities_by_addresses_by_pool_id: HashMap::new(),
        },
        |mut acc: Accumulator, campaign| {
            let campaign_ended = campaign.ended();

            if let CampaignDistributables::Rewards(ref rewards) = campaign.distributables {
                for reward in rewards.iter() {
                    acc.priced_token_addresses_by_chain
                        .entry(campaign.chain_id)
                        .or_default()
                        .insert(reward.address);
                }
            }

            match campaign.target {
                CampaignTarget::AmmPoolLiquidity(ref target) => {
                    if campaign_ended {
                        acc.pool_ids_without_tvl_by_chain
                            // TODO: when cross-chain campaigns are implemented, adjust this
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(target.pool_id);
                    } else {
                        acc.pool_ids_with_tvl_by_chain
                            // TODO: when cross-chain campaigns are implemented, adjust this
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(target.pool_id);

                        if let Some(price_range) = campaign
                            .specification
                            .as_ref()
                            .and_then(|specification| specification.price_range.as_ref())
                        {
                            acc.pools_with_range_goal_by_chain
                                .entry(campaign.chain_id)
                                .or_default()
                                .insert(AmmPoolWithRange {
                                    pool_id: target.pool_id,
                                    dex: target.dex.clone(),
                                    from: price_range.from,
                                    to: price_range.to,
                                });
                        }

                        if let Some(ref specification) = campaign.specification {
                            if let Some(ref whitelist) = specification.whitelist {
                                acc.liquidities_by_addresses_by_pool_id
                                    .entry(campaign.chain_id)
                                    .or_default()
                                    .entry(target.pool_id)
                                    .or_default()
                                    .extend(whitelist.iter().cloned());
                            }

                            if let Some(ref blacklist) = specification.blacklist {
                                acc.liquidities_by_addresses_by_pool_id
                                    .entry(campaign.chain_id)
                                    .or_default()
                                    .entry(target.pool_id)
                                    .or_default()
                                    .extend(blacklist.iter().cloned());
                            }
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
                CampaignTarget::GmxV1Liquidity(ref target) => {
                    acc.gmx_v1_collaterals_brands_by_chain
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
        mut resolved_amm_pools_with_tvl_and_liquidity_by_chain,
        mut resolved_liquidity_in_range_by_chain,
        mut resolved_all_liquity_v2_collaterals_by_chain,
        mut resolved_all_gmx_v1_collaterals_by_chain,
        mut resolved_liquidities_by_addresses_by_pool_id_by_chain,
    ) = try_join!(
        call_context
            .resolver
            .resolve_unpriced_tokens(token_addresses_by_chain)
            .map_err(|err| anyhow::anyhow!("Could not resolve unpriced tokens: {err:?}")),
        call_context
            .resolver
            .resolve_priced_tokens(priced_token_addresses_by_chain)
            .map_err(|err| anyhow::anyhow!("Could not resolve priced tokens: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pools_without_tvl(pool_ids_without_tvl_by_chain)
            .map_err(|err| anyhow::anyhow!("Could not resolve AMM pools without TVL: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pools_with_tvl_and_liquidity(pool_ids_with_tvl_by_chain)
            .map_err(|err| anyhow::anyhow!("Could not resolve AMM pools with TVL: {err:?}")),
        resolve_liquidity_in_range(call_context.clone(), pools_with_range_goal_by_chain,).map_err(
            |err| anyhow::anyhow!("Could not resolve active tick and liquidity in range: {err:?}")
        ),
        call_context
            .resolver
            .resolve_all_liquity_v2_collaterals(liquity_v2_collaterals_brands_by_chain)
            .map_err(|err| anyhow::anyhow!("Could not resolve Liquity v2 collaterals: {err:?}")),
        call_context
            .resolver
            .resolve_all_gmx_v1_collaterals(gmx_v1_collaterals_brands_by_chain)
            .map_err(|err| anyhow::anyhow!("Could not resolve GMX v1 collaterals: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pool_liquidities_by_addresses(liquidities_by_addresses_by_pool_id)
            .map_err(|err| anyhow::anyhow!("Could not resolve liquidities by addresses: {err:?}"))
    )?;

    let mut processed_campaigns = vec![];
    for campaign in campaigns.into_iter() {
        let chain_id = campaign.chain_id;
        processed_campaigns.push(process_campaign(
            campaign,
            resolved_priced_tokens_by_chain.entry(chain_id).or_default(),
            resolved_amm_pools_with_tvl_and_liquidity_by_chain
                .entry(chain_id)
                .or_default(),
            resolved_liquidity_in_range_by_chain
                .entry(chain_id)
                .or_default(),
            resolved_all_liquity_v2_collaterals_by_chain
                .entry(chain_id)
                .or_default(),
            resolved_all_gmx_v1_collaterals_by_chain
                .entry(chain_id)
                .or_default(),
            resolved_liquidities_by_addresses_by_pool_id_by_chain
                .entry(chain_id)
                .or_default(),
        )?);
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

    for (chain_id, brands) in resolved_all_liquity_v2_collaterals_by_chain.iter() {
        let by_chain_id = resolved_priced_tokens.entry(*chain_id).or_default();
        for (_, collaterals) in brands.iter() {
            for (address, collateral) in collaterals.iter() {
                by_chain_id.insert(
                    UtoipaAddress(*address),
                    PricedToken {
                        decimals: collateral.decimals,
                        name: collateral.name.clone(),
                        symbol: collateral.symbol.clone(),
                        usd_price: collateral.usd_price,
                    },
                );
            }
        }
    }

    for (chain_id, brands) in resolved_all_gmx_v1_collaterals_by_chain.iter() {
        let by_chain_id = resolved_priced_tokens.entry(*chain_id).or_default();
        for (_, collaterals) in brands.iter() {
            for (address, collateral) in collaterals.iter() {
                by_chain_id.insert(
                    UtoipaAddress(*address),
                    PricedToken {
                        decimals: collateral.decimals,
                        name: collateral.name.clone(),
                        symbol: collateral.symbol.clone(),
                        usd_price: collateral.usd_price,
                    },
                );
            }
        }
    }

    let mut resolved_amm_pools: HashMap<i32, HashMap<UtoipaAmmPoolId, AmmPool>> = HashMap::new();
    for (chain_id, pools) in resolved_amm_pools_without_tvl_by_chain.into_iter() {
        let pools_by_chain = resolved_amm_pools.entry(chain_id).or_default();
        let tokens_by_chain = resolved_tokens.entry(chain_id).or_default();
        for (pool_id, pool) in pools.into_iter() {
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
            pools_by_chain.insert(UtoipaAmmPoolId(pool_id), pool.into());
        }
    }

    for (chain_id, pools) in resolved_amm_pools_with_tvl_and_liquidity_by_chain.into_iter() {
        let pools_by_chain = resolved_amm_pools.entry(chain_id).or_default();
        let tokens_by_chain = resolved_tokens.entry(chain_id).or_default();
        for (pool_id, pool) in pools.into_iter() {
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
            pools_by_chain.insert(UtoipaAmmPoolId(pool_id), pool.into());
        }
    }

    Ok(CampaignsResponse {
        resolved_tokens,
        resolved_priced_tokens,
        resolved_amm_pools,
        campaigns: processed_campaigns,
    })
}

fn process_campaign(
    campaign: Campaign,
    resolved_priced_tokens: &HashMap<Address, ResolverPricedToken>,
    resolved_amm_pools_with_tvl_and_liquidity: &HashMap<
        AmmPoolId,
        ResolverAmmPoolWithTvlAndLiquidity,
    >,
    resolved_liquidities_in_range: &HashMap<AmmPoolWithRange, U256>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
    resolved_gmx_v1_collaterals: &HashMap<String, HashMap<Address, GmxV1Collateral>>,
    resolved_liquidities_by_addresses_by_pool_id: &HashMap<AmmPoolId, HashMap<Address, U256>>,
) -> anyhow::Result<ProcessedCampaign> {
    let (distributables, snapshotted_at) = process_distributables(&campaign)?;
    let apr = if campaign.ended() {
        None
    } else {
        process_apr(
            &campaign,
            resolved_priced_tokens,
            resolved_amm_pools_with_tvl_and_liquidity,
            resolved_liquidities_in_range,
            resolved_liquity_v2_collaterals,
            resolved_gmx_v1_collaterals,
            resolved_liquidities_by_addresses_by_pool_id,
        )?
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
                pool_id: target.pool_id.into(),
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
        CampaignTarget::GmxV1Liquidity(ref target) => ProcessedCampaignTarget {
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::GmxV1Liquidity {
                brand: target.brand.clone(),
                collateral: target.collateral_address.into(),
            },
        },
    }
}

fn process_distributables(
    campaign: &Campaign,
) -> anyhow::Result<(ProcessedCampaignDistributables, Option<i32>)> {
    let full_duration = campaign.to - campaign.from;
    let full_duration: U256 = full_duration
        .try_into()
        .context("Could not convert full duration")?;
    let now = Utc::now().timestamp() as i32;
    let remaining_duration: U256 = if now < campaign.from {
        campaign.to - campaign.from
    } else if campaign.from <= now && now < campaign.to {
        campaign.to - now
    } else {
        0
    }
    .try_into()
    .context("Could not convert remaining duration")?;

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

fn process_apr(
    campaign: &Campaign,
    resolved_priced_tokens: &HashMap<Address, ResolverPricedToken>,
    resolved_amm_pools: &HashMap<AmmPoolId, ResolverAmmPoolWithTvlAndLiquidity>,
    resolved_liquidities_in_range: &HashMap<AmmPoolWithRange, U256>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
    resolved_gmx_v1_collaterals: &HashMap<String, HashMap<Address, GmxV1Collateral>>,
    resolved_liquidities_by_addresses_by_pool_id: &HashMap<AmmPoolId, HashMap<Address, U256>>,
) -> anyhow::Result<Option<f64>> {
    let apr = match campaign.distributables {
        CampaignDistributables::Rewards(ref rewards) => {
            let mut rewards_usd_value = 0.0;
            for reward in rewards.iter() {
                let resolved_reward =
                    resolved_priced_tokens
                        .get(&reward.address)
                        .with_context(|| {
                            format!(
                                "Missing resolved reward in chain with id {} with address {}",
                                campaign.chain_id, reward.address
                            )
                        })?;

                let humanized_amount: f64 =
                    format_units(reward.amount, resolved_reward.decimals as u8)?.parse()?;

                rewards_usd_value += humanized_amount * resolved_reward.usd_price;
            }

            let usd_tvl = process_usd_tvl(
                campaign,
                resolved_amm_pools,
                resolved_liquidities_in_range,
                resolved_liquity_v2_collaterals,
                resolved_gmx_v1_collaterals,
                resolved_liquidities_by_addresses_by_pool_id,
            )
            .with_context(|| {
                format!(
                    "Could not process USD TVL for campaign with id {} in chain with id {}",
                    campaign.id, campaign.chain_id
                )
            })?;

            if usd_tvl == 0.0 {
                Some(MAX_APR)
            } else {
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
        }
        CampaignDistributables::Points(_) => None,
    };

    Ok(apr)
}

fn process_usd_tvl(
    campaign: &Campaign,
    resolved_amm_pools: &HashMap<AmmPoolId, ResolverAmmPoolWithTvlAndLiquidity>,
    resolved_liquidities_in_range: &HashMap<AmmPoolWithRange, U256>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
    resolved_gmx_v1_collaterals: &HashMap<String, HashMap<Address, GmxV1Collateral>>,
    resolved_liquidities_by_addresses_by_pool_id: &HashMap<AmmPoolId, HashMap<Address, U256>>,
) -> anyhow::Result<f64> {
    match campaign.target {
        CampaignTarget::AmmPoolLiquidity(ref target) => {
            let resolved_amm_pool = resolved_amm_pools.get(&target.pool_id).with_context(|| {
                format!(
                    "Missing resolved pool in chain with id {} with pool id {}",
                    campaign.chain_id, target.pool_id
                )
            })?;

            let adjusted_liquidity = if let Some(ref specification) = campaign.specification {
                if let Some(ref price_range) = specification.price_range {
                    if let Some(range_liquidity) =
                        resolved_liquidities_in_range.get(&AmmPoolWithRange {
                            pool_id: target.pool_id,
                            dex: target.dex.clone(),
                            from: price_range.from,
                            to: price_range.to,
                        })
                    {
                        *range_liquidity
                    } else {
                        resolved_amm_pool.liquidity
                    }
                } else if let Some(ref whitelist) = specification.whitelist {
                    let mut valid_liquidity = U256::ZERO;
                    for address in whitelist {
                        if let Some(Some(liquidity)) = resolved_liquidities_by_addresses_by_pool_id
                            .get(&target.pool_id)
                            .map(|by_pool| by_pool.get(address))
                        {
                            valid_liquidity += liquidity;
                        }
                    }
                    valid_liquidity
                } else if let Some(ref blacklist) = specification.blacklist {
                    let mut valid_liquidity = resolved_amm_pool.liquidity;
                    for address in blacklist {
                        if let Some(Some(liquidity)) = resolved_liquidities_by_addresses_by_pool_id
                            .get(&target.pool_id)
                            .map(|by_pool| by_pool.get(address))
                        {
                            if let Some(new_valid_liquidity) =
                                valid_liquidity.checked_sub(*liquidity)
                            {
                                valid_liquidity = new_valid_liquidity;
                            } else {
                                valid_liquidity = U256::ZERO;
                                break;
                            }
                        }
                    }
                    valid_liquidity
                } else {
                    resolved_amm_pool.liquidity
                }
            } else {
                resolved_amm_pool.liquidity
            };

            let usd_tvl_multiplier: u64 = (adjusted_liquidity * U256_1_000_000
                / resolved_amm_pool.liquidity)
                .min(U256_1_000_000)
                .try_into()?;
            let usd_tvl_multiplier = (usd_tvl_multiplier as f64) / 1_000_000.0;

            Ok(resolved_amm_pool.usd_tvl * usd_tvl_multiplier)
        }
        CampaignTarget::LiquityV2Debt(ref target) => Ok(resolved_liquity_v2_collaterals
            .get(&target.brand)
            .with_context(|| {
                format!(
                    "Missing resolved collaterals for brand {} in chain with id {}",
                    target.brand, campaign.chain_id
                )
            })?
            .get(&target.collateral_address)
            .with_context(|| {
                format!(
                    "Missing resolved collateral with address {} for brand {} in chain with id {}",
                    target.collateral_address, target.brand, campaign.chain_id
                )
            })?
            .minted_debt),
        CampaignTarget::LiquityV2StabilityPool(ref target) => Ok(resolved_liquity_v2_collaterals
            .get(&target.brand)
            .with_context(|| {
                format!(
                    "Missing resolved collaterals for brand {} in chain with id {}",
                    target.brand, campaign.chain_id
                )
            })?
            .get(&target.collateral_address)
            .with_context(|| {
                format!(
                    "Missing resolved collateral with address {} for brand {} in chain with id {}",
                    target.collateral_address, target.brand, campaign.chain_id
                )
            })?
            .stability_pool_debt),
        CampaignTarget::GmxV1Liquidity(ref target) => Ok(resolved_gmx_v1_collaterals
            .get(&target.brand)
            .with_context(|| {
                format!(
                    "Missing resolved collaterals for brand {} in chain with id {}",
                    target.brand, campaign.chain_id
                )
            })?
            .get(&target.collateral_address)
            .with_context(|| {
                format!(
                    "Missing resolved collateral with address {} for brand {} in chain with id {}",
                    target.collateral_address, target.brand, campaign.chain_id
                )
            })?
            .usd_tvl),
    }
}

// TODO: this should probably be moved to the resolver, with some caching
async fn resolve_liquidity_in_range(
    call_context: Arc<CallContext>,
    filter: HashMap<i32, HashSet<AmmPoolWithRange>>,
) -> anyhow::Result<HashMap<i32, HashMap<AmmPoolWithRange, U256>>> {
    let mut futures = FuturesUnordered::new();

    for (chain_id, chain_filter) in filter {
        let chain_context = call_context
            .chain_context
            .get(&chain_id)
            .with_context(|| format!("Unsupported chain {chain_id}"))?;

        for amm_pool_with_range in chain_filter {
            futures.push(
                chain_context
                    .ticks_amm_subgraph_clients
                    .get(&amm_pool_with_range.dex)
                    .with_context(|| format!("Unsupported dex {}", amm_pool_with_range.dex))?
                    .fetch_active_tick_and_liquidity_in_range(
                        amm_pool_with_range.pool_id,
                        amm_pool_with_range.from,
                        amm_pool_with_range.to,
                    )
                    .map_ok(move |response| {
                        (
                            chain_context.chain_id,
                            amm_pool_with_range.dex.clone(),
                            amm_pool_with_range.pool_id,
                            response,
                        )
                    }),
            );
        }
    }

    let mut out: HashMap<i32, HashMap<AmmPoolWithRange, U256>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_id, dex, pool_id, liquidity_in_range) = result?;
        out.entry(chain_id).or_default().insert(
            AmmPoolWithRange {
                pool_id,
                dex,
                from: liquidity_in_range.liquidity_in_range.from,
                to: liquidity_in_range.liquidity_in_range.to,
            },
            liquidity_in_range.liquidity_in_range.liquidity,
        );
    }

    Ok(out)
}
