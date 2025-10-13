use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{B256, U256, utils::format_units};
use anyhow::Context;
use chrono::Utc;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId,
        campaign_target::CampaignTarget, chain_type::ChainType, serde::SerdeU256,
        specification::KpiGoal,
    },
    unwrap_or_api_error,
};
use metrom_resolver_client::{
    AaveV3Collateral, AmmPoolWithTvlAndLiquidity, GmxV1Collateral, LiquityV2Collateral,
    PricedToken, PricedTokenWithTotalSupply, Token,
};
use serde::{Deserialize, Serialize};
use tokio::try_join;
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    constants::{F64_100, MAX_APR, SECONDS_IN_YEAR},
    db::campaigns::{Campaign, CampaignStatus, SpecificationWithKpiMeasurement},
    types::{
        AaveV3CollateralWithoutAddress, AmmPool, CallContext, LiquityV2CollateralWithoutAddress,
        PricedTokenWithTotalSupplyWithoutAddress,
    },
};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetCampaignsQuery {
    /// Optionally filters the campaigns by their status.
    pub status: Option<CampaignStatus>,
    /// Optionally filters the campaigns by their owner.
    pub owner: Option<Address>,
    /// Optionally filters the campaigns by the chain type where they live in.
    pub chain_type: Option<ChainType>,
    /// Optionally filters the campaigns by the chain where they live in.
    pub chain_id: Option<i32>,
    /// Optionally filters the campaigns by their targeted protocol.
    pub protocol: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedReward {
    /// The reward token
    pub token: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The reward total amount
    pub amount: SerdeU256,
    #[schema(value_type = String, example = "50000000")]
    /// The reward remaining amount
    pub remaining: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum ProcessedCampaignTargetPayload {
    Empty,
    #[serde(rename_all = "camelCase")]
    AmmPoolLiquidity {
        /// The id of the targeted pool
        pool_id: AmmPoolId,
    },
    #[serde(rename_all = "camelCase")]
    LiquityV2Debt {
        /// The targeted Liquity v2 brand
        brand: String,
        /// The targeted Liquity v2 collateral token address
        collateral: Address,
    },
    #[serde(rename_all = "camelCase")]
    LiquityV2StabilityPool {
        /// The targeted Liquity v2 brand
        brand: String,
        /// The targeted Liquity v2 collateral token address
        collateral: Address,
    },
    #[serde(rename_all = "camelCase")]
    GmxV1Liquidity {
        /// The targeted GMX v1 brand
        brand: String,
    },
    #[serde(rename_all = "camelCase")]
    AaveV3Supply {
        /// The targeted Aave v3 brand
        brand: String,
        /// The targeted Aave v3 market
        market: Address,
        /// The targeted Aave v3 collateral
        collateral: Address,
    },
    #[serde(rename_all = "camelCase")]
    AaveV3Borrow {
        /// The targeted Aave v3 brand
        brand: String,
        /// The targeted Aave v3 market
        market: Address,
        /// The targeted Aave v3 collateral
        collateral: Address,
    },
    #[serde(rename_all = "camelCase")]
    AaveV3NetSupply {
        /// The targeted Aave v3 brand
        brand: String,
        /// The targeted Aave v3 market
        market: Address,
        /// The targeted Aave v3 collateral
        collateral: Address,
    },
    #[serde(rename_all = "camelCase")]
    AaveV3BridgeAndSupply {
        /// The targeted bridge brand
        bridge_brand: String,
        /// The targeted Aave v3 brand
        aave_v3_brand: String,
        /// The targeted Aave v3 market
        aave_v3_market: Address,
        /// The targeted Aave v3 collateral
        aave_v3_collateral: Address,
        #[schema(value_type = String, example = "50000000")]
        /// The boosting factor in ppm for bridge-and-supply weights
        boosting_factor: SerdeU256,
    },
    #[serde(rename_all = "camelCase")]
    HoldFungibleAsset {
        /// The targeted asset address
        address: Address,
        /// A list of asset addresses that can represent a staking position for the tracked asset
        staking_asset_addresses: Vec<Address>,
    },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedCampaignTarget {
    chain_type: ChainType,
    chain_id: i32,
    #[serde(flatten)]
    payload: ProcessedCampaignTargetPayload,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum ProcessedCampaignDistributables {
    #[serde(rename_all = "camelCase")]
    Tokens {
        /// The list of rewards
        list: Vec<ProcessedReward>,
    },
    #[serde(rename_all = "camelCase")]
    Points {
        #[schema(value_type = String, example = "10000000")]
        /// The points amount
        amount: SerdeU256,
    },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedCampaign {
    /// The chain type
    chain_type: ChainType,
    /// The chain id
    chain_id: i32,
    #[schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001")]
    /// The campaign id
    id: B256,
    /// Start timestamp
    from: i32,
    /// End timestamp
    to: i32,
    /// Creation timestamp
    created_at: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Last snapshot timestamp
    snapshotted_at: Option<i32>,
    /// The campaign's target
    target: ProcessedCampaignTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's specification
    specification: Option<SpecificationWithKpiMeasurement>,
    /// The campaign's distributables (rewards or points)
    distributables: ProcessedCampaignDistributables,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's APR
    apr: Option<f64>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignsResponse {
    /// The resolved tokens
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, Token>>>)]
    pub resolved_tokens: ByChainTypeAndId<HashMap<Address, Token>>,
    /// The resolved priced tokens
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, PricedToken>>>)]
    pub resolved_priced_tokens: ByChainTypeAndId<HashMap<Address, PricedToken>>,
    /// The resolved priced tokens with total supplies
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, PricedTokenWithTotalSupplyWithoutAddress>>>)]
    pub resolved_priced_token_with_total_supplies:
        ByChainTypeAndId<HashMap<Address, PricedTokenWithTotalSupplyWithoutAddress>>,
    /// The resolved AMM pools
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, AmmPool>>>)]
    pub resolved_amm_pools: ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>>,
    /// The resolved Liquity v2 collaterals
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, HashMap<String, LiquityV2CollateralWithoutAddress>>>>)]
    pub resolved_liquity_v2_collaterals:
        ByChainTypeAndId<HashMap<String, HashMap<Address, LiquityV2CollateralWithoutAddress>>>,
    /// The resolved Aave v3 collaterals
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, HashMap<Address, HashMap<Address, AaveV3CollateralWithoutAddress>>>>>)]
    #[allow(clippy::type_complexity)]
    pub resolved_aave_v3_collaterals: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashMap<Address, AaveV3CollateralWithoutAddress>>>,
    >,
    /// The campaigns
    pub campaigns: Vec<ProcessedCampaign>,
}

/// Gets Metrom campaigns.
///
/// Gets all the valid campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    operation_id = "get-campaigns-v2",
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
    Ok(warp::reply::json(&unwrap_or_api_error!(
        get_campaigns_internal(call_context, query).await,
        "Could not get campaigns"
    )))
}

pub async fn get_campaigns_internal(
    call_context: Arc<CallContext>,
    query: GetCampaignsQuery,
) -> anyhow::Result<CampaignsResponse> {
    let campaigns = if let Some(owner) = query.owner {
        let mut futures = FuturesUnordered::<_>::new();
        for (chain_type, chains) in call_context.chain_context.iter() {
            for (chain_id, chain_context) in chains.iter() {
                if query.chain_type.is_some_and(|param| param != *chain_type) {
                    continue;
                }

                if query.chain_id.is_some_and(|param| param != *chain_id) {
                    continue;
                }

                futures.push(
                    chain_context
                        .data_sources
                        .try_get_metrom(*chain_type, *chain_id)
                        .context("No Metrom data source")?
                        .fetch_campaign_ids_by_owner(owner)
                        .map_ok(|ids| ids.into_iter().map(|id| (*chain_type, *chain_id, id))),
                );
            }
        }

        let mut tuples = vec![];
        while let Some(result) = futures.next().await {
            tuples.extend(result.context("Could not fetch campaign ids")?);
        }

        if tuples.is_empty() {
            vec![]
        } else {
            call_context
                .db
                .get_campaigns_by_chain_type_chain_id_and_id(tuples)
                .await
                .context("Could not get campaigns by chain type, id, and campaign id tuples")?
        }
    } else {
        call_context
            .db
            .get_campaigns(
                query.chain_type,
                query.chain_id,
                query.protocol,
                query.status,
            )
            .await
            .context("Could not read campaigns from the database")?
    };

    if campaigns.is_empty() {
        Ok(CampaignsResponse {
            resolved_tokens: HashMap::new(),
            resolved_priced_tokens: HashMap::new(),
            resolved_priced_token_with_total_supplies: HashMap::new(),
            resolved_amm_pools: HashMap::new(),
            resolved_liquity_v2_collaterals: HashMap::new(),
            resolved_aave_v3_collaterals: HashMap::new(),
            campaigns: vec![],
        })
    } else {
        process_campaigns(campaigns, call_context.clone()).await
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignResponse {
    /// The resolved tokens
    #[schema(value_type = ByChainTypeAndId<HashMap<String, Token>>)]
    pub resolved_tokens: ByChainTypeAndId<HashMap<Address, Token>>,
    /// The resolved priced tokens
    #[schema(value_type = ByChainTypeAndId<HashMap<String, PricedToken>>)]
    pub resolved_priced_tokens: ByChainTypeAndId<HashMap<Address, PricedToken>>,
    /// The resolved priced tokens with total supplies
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, PricedTokenWithTotalSupplyWithoutAddress>>>)]
    pub resolved_priced_token_with_total_supplies:
        ByChainTypeAndId<HashMap<Address, PricedTokenWithTotalSupplyWithoutAddress>>,
    /// The resolved AMM pools
    #[schema(value_type = ByChainTypeAndId<HashMap<String, AmmPool>>)]
    pub resolved_amm_pools: ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>>,
    /// The resolved Liquity v2 collaterals
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, HashMap<String, LiquityV2CollateralWithoutAddress>>>>)]
    pub resolved_liquity_v2_collaterals:
        ByChainTypeAndId<HashMap<String, HashMap<Address, LiquityV2CollateralWithoutAddress>>>,
    /// The resolved Aave v3 collaterals
    #[schema(value_type = HashMap<String, HashMap<i32, HashMap<String, HashMap<Address, HashMap<Address, AaveV3CollateralWithoutAddress>>>>>)]
    #[allow(clippy::type_complexity)]
    pub resolved_aave_v3_collaterals: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashMap<Address, AaveV3CollateralWithoutAddress>>>,
    >,
    /// The campaign
    pub campaign: ProcessedCampaign,
}

/// Gets a single Metrom campaign by chain type, chain id and id.
///
/// Gets the Metrom campaign that lives on the given chain and has the given id, if any.
#[utoipa::path(
    get,
    operation_id = "get-campaign-v2",
    path = "/campaigns/{chainType}/{chainId}/{id}",
    tag = "Campaigns",
    params(
        ("chainType" = ChainType, Path, description = "The type of the chain where the campaign lives on."),
        ("chainId" = i32, Path, description = "The id of the chain where the campaign lives on."),
        ("id" = String, Path, description = "The id of the campaign.")
    ),
    responses(
        (status = 200, description = "The campaign that lives on the given chain and has the given id.", body = CampaignResponse)
    )
)]
pub async fn get_campaign(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    id: B256,
) -> Result<impl Reply, Rejection> {
    Ok(warp::reply::json(&unwrap_or_api_error!(
        get_campaign_internal(call_context, chain_type, chain_id, id).await,
        "Could not get campaign"
    )))
}

pub async fn get_campaign_internal(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    id: B256,
) -> anyhow::Result<CampaignResponse> {
    let campaign =
        call_context
            .db
            .get_campaign_by_id(chain_type, chain_id, id)
            .await.with_context(|| format!(
        "Could not read campaign with id {id} in chain with type {chain_type} and id {chain_id} from the database"
    ))?;

    let mut response =
        process_campaigns(vec![campaign], call_context.clone()).await.with_context(|| format!(
        "Could not process campaign with id {id} in chain with type {chain_type} and id {chain_id}"
    ))?;

    if response.campaigns.len() != 1 {
        anyhow::bail!(
            "Inconsistent number of processed campaigns: {}, expected 1 while getting campaign with id {} in chain with type {} and id {}",
            response.campaigns.len(),
            id,
            chain_type,
            chain_id
        );
    }

    Ok(CampaignResponse {
        resolved_tokens: response.resolved_tokens,
        resolved_priced_tokens: response.resolved_priced_tokens,
        resolved_priced_token_with_total_supplies: response
            .resolved_priced_token_with_total_supplies,
        resolved_amm_pools: response.resolved_amm_pools,
        resolved_liquity_v2_collaterals: response.resolved_liquity_v2_collaterals,
        resolved_aave_v3_collaterals: response.resolved_aave_v3_collaterals,
        campaign: response.campaigns.pop().unwrap(),
    })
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
    struct ResolverSelectors {
        token_addresses: ByChainTypeAndId<HashSet<Address>>,
        priced_token_addresses: ByChainTypeAndId<HashSet<Address>>,
        priced_token_with_total_supplies_addresses: ByChainTypeAndId<HashSet<Address>>,
        pool_ids_without_tvl: ByChainTypeAndId<HashSet<AmmPoolId>>,
        pool_ids_with_tvl: ByChainTypeAndId<HashSet<AmmPoolId>>,
        pools_with_range_goal: ByChainTypeAndId<HashSet<AmmPoolWithRange>>,
        liquity_v2_collaterals_brands: ByChainTypeAndId<HashSet<String>>,
        gmx_v1_collaterals_brands: ByChainTypeAndId<HashSet<String>>,
        liquidities_by_addresses_by_pool_id: ByChainTypeAndId<HashMap<AmmPoolId, HashSet<Address>>>,
        aave_v3_brands_and_markets_and_collaterals:
            ByChainTypeAndId<HashMap<String, HashMap<Address, HashSet<Address>>>>,
    }

    let selectors = campaigns.iter().fold(
        ResolverSelectors {
            token_addresses: HashMap::new(),
            priced_token_addresses: HashMap::new(),
            priced_token_with_total_supplies_addresses: HashMap::new(),
            pool_ids_without_tvl: HashMap::new(),
            pool_ids_with_tvl: HashMap::new(),
            pools_with_range_goal: HashMap::new(),
            liquity_v2_collaterals_brands: HashMap::new(),
            gmx_v1_collaterals_brands: HashMap::new(),
            liquidities_by_addresses_by_pool_id: HashMap::new(),
            aave_v3_brands_and_markets_and_collaterals: HashMap::new(),
        },
        |mut acc: ResolverSelectors, campaign| {
            let campaign_ended = campaign.ended();

            for distributable in &campaign.distributables {
                if let Some(asset) = distributable.asset {
                    acc.priced_token_addresses
                        .entry(campaign.chain_type)
                        .or_default()
                        .entry(campaign.chain_id)
                        .or_default()
                        .insert(asset);
                }
            }

            match campaign.target {
                CampaignTarget::AmmPoolLiquidity(ref target)
                | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(ref target) => {
                    if campaign_ended {
                        acc.pool_ids_without_tvl
                            .entry(campaign.chain_type)
                            .or_default()
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(target.pool);
                    } else {
                        acc.pool_ids_with_tvl
                            .entry(campaign.chain_type)
                            .or_default()
                            .entry(campaign.chain_id)
                            .or_default()
                            .insert(target.pool);

                        if let Some(price_range) = campaign
                            .specification
                            .as_ref()
                            .and_then(|specification| specification.price_range.as_ref())
                        {
                            acc.pools_with_range_goal
                                .entry(campaign.chain_type)
                                .or_default()
                                .entry(campaign.chain_id)
                                .or_default()
                                .insert(AmmPoolWithRange {
                                    pool_id: target.pool,
                                    dex: target.dex.clone(),
                                    from: price_range.from,
                                    to: price_range.to,
                                });
                        }

                        if let Some(ref specification) = campaign.specification {
                            if let Some(ref whitelist) = specification.whitelist {
                                acc.liquidities_by_addresses_by_pool_id
                                    .entry(campaign.chain_type)
                                    .or_default()
                                    .entry(campaign.chain_id)
                                    .or_default()
                                    .entry(target.pool)
                                    .or_default()
                                    .extend(whitelist.iter().cloned());
                            }

                            if let Some(ref blacklist) = specification.blacklist {
                                acc.liquidities_by_addresses_by_pool_id
                                    .entry(campaign.chain_type)
                                    .or_default()
                                    .entry(campaign.chain_id)
                                    .or_default()
                                    .entry(target.pool)
                                    .or_default()
                                    .extend(blacklist.iter().cloned());
                            }
                        }
                    }
                }
                CampaignTarget::LiquityV2Debt(ref target)
                | CampaignTarget::LiquityV2StabilityPool(ref target) => {
                    acc.liquity_v2_collaterals_brands
                        .entry(campaign.chain_type)
                        .or_default()
                        .entry(campaign.chain_id)
                        .or_default()
                        .insert(target.brand.clone());
                }
                CampaignTarget::GmxV1Liquidity(ref target) => {
                    acc.gmx_v1_collaterals_brands
                        .entry(campaign.chain_type)
                        .or_default()
                        .entry(campaign.chain_id)
                        .or_default()
                        .insert(target.brand.clone());
                }
                CampaignTarget::Empty(_) => {
                    // do nothing
                }
                CampaignTarget::AaveV3Supply(ref target)
                | CampaignTarget::AaveV3Borrow(ref target)
                | CampaignTarget::AaveV3NetSupply(ref target) => {
                    acc.aave_v3_brands_and_markets_and_collaterals
                        .entry(campaign.chain_type)
                        .or_default()
                        .entry(campaign.chain_id)
                        .or_default()
                        .entry(target.brand.clone())
                        .or_default()
                        .entry(target.market)
                        .or_default()
                        .insert(target.collateral);
                }
                CampaignTarget::AaveV3BridgeAndSupply(ref target) => {
                    acc.aave_v3_brands_and_markets_and_collaterals
                        .entry(campaign.chain_type)
                        .or_default()
                        .entry(campaign.chain_id)
                        .or_default()
                        .entry(target.aave_v3_brand.clone())
                        .or_default()
                        .entry(target.aave_v3_market)
                        .or_default()
                        .insert(target.aave_v3_collateral);
                }
                CampaignTarget::HoldFungibleAsset(ref target) => {
                    let mut token_addresses = vec![target.asset];
                    token_addresses.extend(target.staking_assets.iter().copied());

                    acc.priced_token_with_total_supplies_addresses
                        .entry(campaign.chain_type)
                        .or_default()
                        .entry(campaign.chain_id)
                        .or_default()
                        .extend(token_addresses);
                }
            };

            acc
        },
    );

    let (
        resolved_tokens,
        mut resolved_priced_token_with_total_supplies,
        mut resolved_priced_tokens,
        resolved_amm_pools_without_tvl,
        mut resolved_amm_pools_with_tvl_and_liquidity,
        mut resolved_liquidity_in_range,
        mut resolved_all_liquity_v2_collaterals,
        mut resolved_all_gmx_v1_collaterals,
        mut resolved_liquidities_by_addresses_by_pool_id,
        mut resolved_all_aave_v3_collaterals,
    ) = try_join!(
        call_context
            .resolver
            .resolve_unpriced_tokens(selectors.token_addresses)
            .map_err(|err| anyhow::anyhow!("Could not resolve unpriced tokens: {err:?}")),
        call_context
            .resolver
            .resolve_priced_tokens_with_total_supply(
                selectors.priced_token_with_total_supplies_addresses
            )
            .map_err(|err| anyhow::anyhow!("Could not resolve priced token with TVLs: {err:?}")),
        call_context
            .resolver
            .resolve_priced_tokens(selectors.priced_token_addresses)
            .map_err(|err| anyhow::anyhow!("Could not resolve priced tokens: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pools_without_tvl(selectors.pool_ids_without_tvl)
            .map_err(|err| anyhow::anyhow!("Could not resolve AMM pools without TVL: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pools_with_tvl_and_liquidity(selectors.pool_ids_with_tvl)
            .map_err(|err| anyhow::anyhow!("Could not resolve AMM pools with TVL: {err:?}")),
        resolve_liquidity_in_range(call_context.clone(), selectors.pools_with_range_goal).map_err(
            |err| anyhow::anyhow!("Could not resolve active tick and liquidity in range: {err:?}")
        ),
        call_context
            .resolver
            .resolve_all_liquity_v2_collaterals(selectors.liquity_v2_collaterals_brands)
            .map_err(|err| anyhow::anyhow!("Could not resolve Liquity v2 collaterals: {err:?}")),
        call_context
            .resolver
            .resolve_all_gmx_v1_collaterals(selectors.gmx_v1_collaterals_brands)
            .map_err(|err| anyhow::anyhow!("Could not resolve GMX v1 collaterals: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pool_liquidities_by_addresses(
                selectors.liquidities_by_addresses_by_pool_id
            )
            .map_err(|err| anyhow::anyhow!("Could not resolve liquidities by addresses: {err:?}")),
        call_context
            .resolver
            .resolve_all_aave_v3_collaterals(selectors.aave_v3_brands_and_markets_and_collaterals)
            .map_err(|err| anyhow::anyhow!("Could not resolve Aave v3 collaterals: {err:?}")),
    )?;

    let mut processed_campaigns = vec![];
    for campaign in campaigns.into_iter() {
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;
        processed_campaigns.push(process_campaign(
            campaign,
            resolved_priced_tokens
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
            resolved_priced_token_with_total_supplies
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
            resolved_amm_pools_with_tvl_and_liquidity
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
            resolved_liquidity_in_range
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
            resolved_all_liquity_v2_collaterals
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
            resolved_all_gmx_v1_collaterals
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
            resolved_liquidities_by_addresses_by_pool_id
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
            resolved_all_aave_v3_collaterals
                .entry(chain_type)
                .or_default()
                .entry(chain_id)
                .or_default(),
        )?);
    }

    let mut final_resolved_priced_tokens = resolved_priced_tokens;
    let mut final_resolved_liquity_v2_collaterals: ByChainTypeAndId<
        HashMap<String, HashMap<Address, LiquityV2CollateralWithoutAddress>>,
    > = HashMap::new();

    for (chain_type, chains) in resolved_all_liquity_v2_collaterals.into_iter() {
        let priced_tokens_by_chain_type =
            final_resolved_priced_tokens.entry(chain_type).or_default();
        let liquity_v2_collaterals_by_chain_type = final_resolved_liquity_v2_collaterals
            .entry(chain_type)
            .or_default();
        for (chain_id, tokens) in chains.into_iter() {
            let priced_tokens_by_chain_id =
                priced_tokens_by_chain_type.entry(chain_id).or_default();
            let liquity_v2_collaterals_by_chain_id = liquity_v2_collaterals_by_chain_type
                .entry(chain_id)
                .or_default();
            for (brand, collaterals) in tokens.into_iter() {
                for (address, collateral) in collaterals.into_iter() {
                    priced_tokens_by_chain_id.insert(
                        address,
                        PricedToken {
                            decimals: collateral.decimals,
                            symbol: collateral.symbol,
                            name: collateral.name,
                            usd_price: collateral.usd_price,
                        },
                    );
                    liquity_v2_collaterals_by_chain_id
                        .entry(brand.clone())
                        .or_default()
                        .insert(
                            address,
                            LiquityV2CollateralWithoutAddress {
                                tvl: collateral.tvl.into(),
                                usd_tvl: collateral.usd_tvl,
                                minted_debt: collateral.minted_debt,
                                stability_pool_debt: collateral.stability_pool_debt,
                            },
                        );
                }
            }
        }
    }

    for (chain_type, chains) in resolved_all_gmx_v1_collaterals.into_iter() {
        let by_chain_type = final_resolved_priced_tokens.entry(chain_type).or_default();
        for (chain_id, tokens) in chains.into_iter() {
            let by_chain_id = by_chain_type.entry(chain_id).or_default();
            for (_, collaterals) in tokens.into_iter() {
                for (address, collateral) in collaterals.into_iter() {
                    by_chain_id.insert(
                        address,
                        PricedToken {
                            decimals: collateral.decimals,
                            symbol: collateral.symbol,
                            name: collateral.name,
                            usd_price: collateral.usd_price,
                        },
                    );
                }
            }
        }
    }

    let mut final_resolved_priced_token_with_total_supplies: ByChainTypeAndId<
        HashMap<Address, PricedTokenWithTotalSupplyWithoutAddress>,
    > = HashMap::new();
    for (chain_type, chains) in resolved_priced_token_with_total_supplies.into_iter() {
        let by_chain_type = final_resolved_priced_token_with_total_supplies
            .entry(chain_type)
            .or_default();
        for (chain_id, tokens) in chains.into_iter() {
            let by_chain_id = by_chain_type.entry(chain_id).or_default();
            for (address, token) in tokens.into_iter() {
                by_chain_id.insert(
                    address,
                    PricedTokenWithTotalSupplyWithoutAddress {
                        decimals: token.decimals,
                        symbol: token.symbol,
                        name: token.name,
                        total_supply: token.total_supply.into(),
                        usd_price: token.usd_price,
                        usd_total_supply: token.usd_total_supply,
                    },
                );
            }
        }
    }

    let mut final_resolved_tokens = resolved_tokens;
    let mut final_resolved_amm_pools: ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>> =
        HashMap::new();

    for (chain_type, chains) in resolved_amm_pools_without_tvl.into_iter() {
        let pools_by_chain_type = final_resolved_amm_pools.entry(chain_type).or_default();
        let tokens_by_chain_type = final_resolved_tokens.entry(chain_type).or_default();
        for (chain_id, pools) in chains.into_iter() {
            let pools_by_chain_id = pools_by_chain_type.entry(chain_id).or_default();
            let tokens_by_chain_id = tokens_by_chain_type.entry(chain_id).or_default();
            for (pool_id, pool) in pools.into_iter() {
                for token in pool.tokens.clone().into_iter() {
                    tokens_by_chain_id.insert(
                        token.address,
                        Token {
                            decimals: token.decimals,
                            name: token.name,
                            symbol: token.symbol,
                        },
                    );
                }
                pools_by_chain_id.insert(pool_id, pool.into());
            }
        }
    }

    for (chain_type, chains) in resolved_amm_pools_with_tvl_and_liquidity.into_iter() {
        let pools_by_chain_type = final_resolved_amm_pools.entry(chain_type).or_default();
        let tokens_by_chain_type = final_resolved_tokens.entry(chain_type).or_default();
        for (chain_id, pools) in chains.into_iter() {
            let pools_by_chain_id = pools_by_chain_type.entry(chain_id).or_default();
            let tokens_by_chain_id = tokens_by_chain_type.entry(chain_id).or_default();
            for (pool_id, pool) in pools.into_iter() {
                for token in pool.tokens.clone().into_iter() {
                    tokens_by_chain_id.insert(
                        token.address,
                        Token {
                            decimals: token.decimals,
                            name: token.name,
                            symbol: token.symbol,
                        },
                    );
                }
                pools_by_chain_id.insert(pool_id, pool.into());
            }
        }
    }

    #[allow(clippy::type_complexity)]
    let mut final_resolved_aave_v3_collaterals: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashMap<Address, AaveV3CollateralWithoutAddress>>>,
    > = HashMap::new();
    for (chain_type, chains) in resolved_all_aave_v3_collaterals.into_iter() {
        let tokens_by_chain_type = final_resolved_tokens.entry(chain_type).or_default();
        let collaterals_by_chain_type = final_resolved_aave_v3_collaterals
            .entry(chain_type)
            .or_default();
        for (chain_id, brands) in chains.into_iter() {
            let tokens_by_chain_id = tokens_by_chain_type.entry(chain_id).or_default();
            let collaterals_by_chain_id = collaterals_by_chain_type.entry(chain_id).or_default();
            for (brand, markets) in brands.into_iter() {
                let collaterals_by_brand = collaterals_by_chain_id.entry(brand).or_default();
                for (market, collaterals) in markets.into_iter() {
                    let collaterals_by_market = collaterals_by_brand.entry(market).or_default();
                    for (address, collateral) in collaterals.into_iter() {
                        tokens_by_chain_id.insert(
                            address,
                            Token {
                                decimals: collateral.decimals,
                                name: collateral.name,
                                symbol: collateral.symbol,
                            },
                        );
                        collaterals_by_market.insert(
                            address,
                            AaveV3CollateralWithoutAddress {
                                supply: collateral.supply.into(),
                                usd_supply: collateral.usd_supply,
                                net_supply: collateral.net_supply.into(),
                                usd_net_supply: collateral.usd_net_supply,
                                debt: collateral.debt.into(),
                                usd_debt: collateral.usd_debt,
                            },
                        );
                    }
                }
            }
        }
    }

    Ok(CampaignsResponse {
        resolved_tokens: final_resolved_tokens,
        resolved_priced_tokens: final_resolved_priced_tokens,
        resolved_priced_token_with_total_supplies: final_resolved_priced_token_with_total_supplies,
        resolved_amm_pools: final_resolved_amm_pools,
        resolved_liquity_v2_collaterals: final_resolved_liquity_v2_collaterals,
        resolved_aave_v3_collaterals: final_resolved_aave_v3_collaterals,
        campaigns: processed_campaigns,
    })
}

#[allow(clippy::too_many_arguments)]
fn process_campaign(
    campaign: Campaign,
    resolved_priced_tokens: &HashMap<Address, PricedToken>,
    resolved_priced_token_with_total_supplies: &HashMap<Address, PricedTokenWithTotalSupply>,
    resolved_amm_pools_with_tvl_and_liquidity: &HashMap<AmmPoolId, AmmPoolWithTvlAndLiquidity>,
    resolved_liquidities_in_range: &HashMap<AmmPoolWithRange, U256>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
    resolved_gmx_v1_collaterals: &HashMap<String, HashMap<Address, GmxV1Collateral>>,
    resolved_liquidities_by_addresses_by_pool_id: &HashMap<AmmPoolId, HashMap<Address, U256>>,
    resolved_aave_v3_collaterals: &HashMap<
        String,
        HashMap<Address, HashMap<Address, AaveV3Collateral>>,
    >,
) -> anyhow::Result<ProcessedCampaign> {
    let (distributables, snapshotted_at) = process_distributables(&campaign)?;
    let apr = if campaign.ended() {
        None
    } else {
        process_apr(
            &campaign,
            resolved_priced_tokens,
            resolved_priced_token_with_total_supplies,
            resolved_amm_pools_with_tvl_and_liquidity,
            resolved_liquidities_in_range,
            resolved_liquity_v2_collaterals,
            resolved_gmx_v1_collaterals,
            resolved_liquidities_by_addresses_by_pool_id,
            resolved_aave_v3_collaterals,
        )?
    };

    Ok(ProcessedCampaign {
        chain_type: campaign.chain_type,
        chain_id: campaign.chain_id,
        id: campaign.id,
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
        CampaignTarget::AmmPoolLiquidity(ref target)
        | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(ref target) => {
            ProcessedCampaignTarget {
                chain_type: campaign.chain_type,
                chain_id: campaign.chain_id,
                payload: ProcessedCampaignTargetPayload::AmmPoolLiquidity {
                    pool_id: target.pool,
                },
            }
        }
        CampaignTarget::LiquityV2Debt(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::LiquityV2Debt {
                brand: target.brand.clone(),
                collateral: target.collateral,
            },
        },
        CampaignTarget::LiquityV2StabilityPool(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::LiquityV2StabilityPool {
                brand: target.brand.clone(),
                collateral: target.collateral,
            },
        },
        CampaignTarget::GmxV1Liquidity(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::GmxV1Liquidity {
                brand: target.brand.clone(),
            },
        },
        CampaignTarget::Empty(_) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::Empty,
        },
        CampaignTarget::AaveV3Supply(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::AaveV3Supply {
                brand: target.brand.clone(),
                market: target.market,
                collateral: target.collateral,
            },
        },
        CampaignTarget::AaveV3Borrow(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::AaveV3Borrow {
                brand: target.brand.clone(),
                market: target.market,
                collateral: target.collateral,
            },
        },
        CampaignTarget::AaveV3NetSupply(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::AaveV3NetSupply {
                brand: target.brand.clone(),
                market: target.market,
                collateral: target.collateral,
            },
        },
        CampaignTarget::AaveV3BridgeAndSupply(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::AaveV3BridgeAndSupply {
                bridge_brand: target.bridge_brand.clone(),
                aave_v3_brand: target.aave_v3_brand.clone(),
                aave_v3_market: target.aave_v3_market,
                aave_v3_collateral: target.aave_v3_collateral,
                boosting_factor: target.boosting_factor.into(),
            },
        },
        CampaignTarget::HoldFungibleAsset(ref target) => ProcessedCampaignTarget {
            chain_type: campaign.chain_type,
            chain_id: campaign.chain_id,
            payload: ProcessedCampaignTargetPayload::HoldFungibleAsset {
                address: target.asset,
                staking_asset_addresses: target.staking_assets.clone(),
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

    Ok(
        if campaign
            .distributables
            .first()
            .is_some_and(|distributable| distributable.asset.is_none())
        {
            (
                ProcessedCampaignDistributables::Points {
                    amount: (campaign.distributables.first().unwrap().amount).into(),
                },
                campaign.updated_at,
            )
        } else {
            let mut processed_rewards = vec![];
            for reward in &campaign.distributables {
                processed_rewards.push(ProcessedReward {
                    token: reward.asset.unwrap(),
                    amount: reward.amount.into(),
                    remaining: (reward.amount * remaining_duration / full_duration).into(),
                });
            }

            (
                ProcessedCampaignDistributables::Tokens {
                    list: processed_rewards,
                },
                campaign.snapshotted_at,
            )
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn process_apr(
    campaign: &Campaign,
    resolved_priced_tokens: &HashMap<Address, PricedToken>,
    resolved_priced_token_with_total_supplies: &HashMap<Address, PricedTokenWithTotalSupply>,
    resolved_amm_pools: &HashMap<AmmPoolId, AmmPoolWithTvlAndLiquidity>,
    resolved_liquidities_in_range: &HashMap<AmmPoolWithRange, U256>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
    resolved_gmx_v1_collaterals: &HashMap<String, HashMap<Address, GmxV1Collateral>>,
    resolved_liquidities_by_addresses_by_pool_id: &HashMap<AmmPoolId, HashMap<Address, U256>>,
    resolved_aave_v3_collaterals: &HashMap<
        String,
        HashMap<Address, HashMap<Address, AaveV3Collateral>>,
    >,
) -> anyhow::Result<Option<f64>> {
    if campaign
        .distributables
        .first()
        .is_some_and(|distributable| distributable.asset.is_none())
    {
        return Ok(None);
    }

    let mut rewards_usd_value = 0.0;
    for reward in &campaign.distributables {
        let asset = reward.asset.unwrap();

        let resolved_reward = resolved_priced_tokens.get(&asset).with_context(|| {
            format!(
                "Missing resolved reward in chain with id {} with address {}",
                campaign.chain_id, asset
            )
        })?;

        let humanized_amount: f64 =
            format_units(reward.amount, resolved_reward.decimals as u8)?.parse()?;

        rewards_usd_value += humanized_amount * resolved_reward.usd_price;
    }

    let usd_tvl = process_usd_tvl(
        campaign,
        resolved_priced_token_with_total_supplies,
        resolved_amm_pools,
        resolved_liquidities_in_range,
        resolved_liquity_v2_collaterals,
        resolved_gmx_v1_collaterals,
        resolved_liquidities_by_addresses_by_pool_id,
        resolved_aave_v3_collaterals,
    )
    .with_context(|| {
        format!(
            "Could not process USD TVL for campaign with id {} in chain with id {}",
            campaign.id, campaign.chain_id
        )
    })?;

    Ok(if usd_tvl == 0.0 {
        Some(MAX_APR)
    } else {
        if let Some(specification) = &campaign.specification
            && let Some(kpi) = &specification.kpi
        {
            match kpi.goal {
                KpiGoal::RangePoolTvl {
                    lower_usd_target,
                    upper_usd_target,
                } => {
                    let total_range = upper_usd_target - lower_usd_target;
                    let reached_range = usd_tvl - lower_usd_target;
                    let goal_reached_percentage = reached_range / total_range;
                    let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
                    let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
                    let kpi_reached_percentage =
                        kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
                    let distributable_percentage =
                        minimum_payout_percentage + kpi_reached_percentage;
                    rewards_usd_value *= distributable_percentage;
                }
            }
        }

        let rewards_tvl_ratio = rewards_usd_value / usd_tvl;

        let full_duration: f64 = (campaign.to - campaign.from).into();
        let year_multiplier = SECONDS_IN_YEAR / full_duration;

        Some(rewards_tvl_ratio * year_multiplier * F64_100)
    })
}

#[allow(clippy::too_many_arguments)]
fn process_usd_tvl(
    campaign: &Campaign,
    resolved_priced_token_with_total_supplies: &HashMap<Address, PricedTokenWithTotalSupply>,
    resolved_amm_pools: &HashMap<AmmPoolId, AmmPoolWithTvlAndLiquidity>,
    resolved_liquidities_in_range: &HashMap<AmmPoolWithRange, U256>,
    resolved_liquity_v2_collaterals: &HashMap<String, HashMap<Address, LiquityV2Collateral>>,
    resolved_gmx_v1_collaterals: &HashMap<String, HashMap<Address, GmxV1Collateral>>,
    resolved_liquidities_by_addresses_by_pool_id: &HashMap<AmmPoolId, HashMap<Address, U256>>,
    resolved_aave_v3_collaterals: &HashMap<
        String,
        HashMap<Address, HashMap<Address, AaveV3Collateral>>,
    >,
) -> anyhow::Result<f64> {
    match campaign.target {
        CampaignTarget::AmmPoolLiquidity(ref target) |
            CampaignTarget::JumperWhitelistedAmmPoolLiquidity(ref target) => {
            let resolved_amm_pool = resolved_amm_pools.get(&target.pool).with_context(|| {
                format!(
                    "Missing resolved pool in chain with id {} with pool id {}",
                    campaign.chain_id, target.pool
                )
            })?;

            let adjusted_liquidity = if let Some(ref specification) = campaign.specification {
                if let Some(ref price_range) = specification.price_range {
                    if let Some(range_liquidity) =
                        resolved_liquidities_in_range.get(&AmmPoolWithRange {
                            pool_id: target.pool,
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
                            .get(&target.pool)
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
                            .get(&target.pool)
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
            .get(&target.collateral)
            .with_context(|| {
                format!(
                    "Missing resolved collateral with address {} for brand {} in chain with id {}",
                    target.collateral, target.brand, campaign.chain_id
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
            .get(&target.collateral)
            .with_context(|| {
                format!(
                    "Missing resolved collateral with address {} for brand {} in chain with id {}",
                    target.collateral, target.brand, campaign.chain_id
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
            .iter()
            .fold(0.0, |acc, (_, collateral)| acc + collateral.usd_tvl)),
        CampaignTarget::Empty(_) => Ok(0.0),
        CampaignTarget::AaveV3Supply(ref target) => Ok(resolved_aave_v3_collaterals
            .get(&target.brand)
            .with_context(|| {
                format!(
                    "Missing resolved collaterals for brand {} in chain with id {}",
                    target.brand, campaign.chain_id
                )
            })?
            .get(&target.market)
            .with_context(|| {
                format!(
                    "Missing resolved market with address {} for brand {} in chain with id {}",
                    target.market, target.brand, campaign.chain_id
                )
            })?
            .get(&target.collateral)
            .with_context(|| {
                format!(
                    "Missing resolved collateral {} in  market with address {} for brand {} in chain with id {}",
                    target.collateral, target.market, target.brand, campaign.chain_id
                )
            })?
            .usd_supply),
        CampaignTarget::AaveV3Borrow(ref target) => Ok(resolved_aave_v3_collaterals
            .get(&target.brand)
            .with_context(|| {
                format!(
                    "Missing resolved collaterals for brand {} in chain with id {}",
                    target.brand, campaign.chain_id
                )
            })?
            .get(&target.market)
            .with_context(|| {
                format!(
                    "Missing resolved market with address {} for brand {} in chain with id {}",
                    target.market, target.brand, campaign.chain_id
                )
            })?
            .get(&target.collateral)
            .with_context(|| {
                format!(
                    "Missing resolved collateral {} in  market with address {} for brand {} in chain with id {}",
                    target.collateral, target.market, target.brand, campaign.chain_id
                )
            })?
            .usd_debt),
        CampaignTarget::AaveV3NetSupply(ref target) => Ok(resolved_aave_v3_collaterals
            .get(&target.brand)
            .with_context(|| {
                format!(
                    "Missing resolved collaterals for brand {} in chain with id {}",
                    target.brand, campaign.chain_id
                )
            })?
            .get(&target.market)
            .with_context(|| {
                format!(
                    "Missing resolved market with address {} for brand {} in chain with id {}",
                    target.market, target.brand, campaign.chain_id
                )
            })?
            .get(&target.collateral)
            .with_context(|| {
                format!(
                    "Missing resolved collateral {} in  market with address {} for brand {} in chain with id {}",
                    target.collateral, target.market, target.brand, campaign.chain_id
                )
            })?
            .usd_net_supply),
        CampaignTarget::AaveV3BridgeAndSupply(ref target) => Ok(resolved_aave_v3_collaterals
            .get(&target.aave_v3_brand)
            .with_context(|| {
                format!(
                    "Missing resolved collaterals for brand {} in chain with id {}",
                    target.aave_v3_brand, campaign.chain_id
                )
            })?
            .get(&target.aave_v3_market)
            .with_context(|| {
                format!(
                    "Missing resolved market with address {} for brand {} in chain with id {}",
                    target.aave_v3_market, target.aave_v3_brand, campaign.chain_id
                )
            })?
            .get(&target.aave_v3_collateral)
            .with_context(|| {
                format!(
                    "Missing resolved collateral {} in  market with address {} for brand {} in chain with id {}",
                    target.aave_v3_collateral, target.aave_v3_market, target.aave_v3_brand, campaign.chain_id
                )
            })?.usd_supply),
        CampaignTarget::HoldFungibleAsset(ref target) => Ok(resolved_priced_token_with_total_supplies
            .get(&target.asset)
            .with_context(|| {
                format!(
                    "Missing resolved priced tokens with TVL for asset {} in chain with id {}",
                    target.asset, campaign.chain_id
                )
            })?.usd_total_supply)
    }
}

async fn resolve_liquidity_in_range(
    call_context: Arc<CallContext>,
    filter: ByChainTypeAndId<HashSet<AmmPoolWithRange>>,
) -> anyhow::Result<ByChainTypeAndId<HashMap<AmmPoolWithRange, U256>>> {
    let mut futures = FuturesUnordered::new();

    for (chain_type, chains) in filter.into_iter() {
        for (chain_id, amm_pool_with_range) in chains.into_iter() {
            let chain_context = call_context
                .chain_context_by_type_and_id(chain_type, chain_id)
                .with_context(|| {
                    format!("Unsupported chain with type {chain_type} and id {chain_id}")
                })?;

            for amm_pool_with_range in amm_pool_with_range {
                futures.push(
                    chain_context
                        .data_sources
                        .try_get_ticks_enabled_dex(chain_type, chain_id, &amm_pool_with_range.dex)
                        .with_context(|| format!("Unsupported dex {}", amm_pool_with_range.dex))?
                        .fetch_active_tick_and_liquidity_in_range(
                            amm_pool_with_range.pool_id,
                            amm_pool_with_range.from,
                            amm_pool_with_range.to,
                        )
                        .map_ok(move |response| {
                            (
                                chain_type,
                                chain_id,
                                amm_pool_with_range.dex.clone(),
                                amm_pool_with_range.pool_id,
                                response,
                            )
                        }),
                );
            }
        }
    }

    let mut out: ByChainTypeAndId<HashMap<AmmPoolWithRange, U256>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, dex, pool_id, liquidity_in_range) = result?;
        out.entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(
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
