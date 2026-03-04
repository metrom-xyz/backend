pub mod points;
pub mod rewards;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::U256;
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, Utc};
use futures::TryFutureExt;
use metrom_commons::{
    api_error, get_nested, nested_entry_or_default,
    types::{
        ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId,
        campaign_target::CampaignTarget, chain_type::ChainType, serde::SerdeU256,
    },
    unwrap_or_api_error,
};
use metrom_resolver_client::{AmmPool, Token, TokenWithAddress};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::try_join;
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    db::campaigns::{
        Boosting, Campaign, Distributables, ExtendedCampaignTarget,
        SpecificationWithKpiMeasurement, TurtleIncentive,
    },
    types::{call_context::CallContext, utoipa::AmmPoolWithId},
};

const MAX_PAGE_SIZE: i32 = 20;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2Target {
    /// The targeted Liquity v2 brand
    pub brand: String,
    /// The targeted collateral token.
    pub collateral: TokenWithAddress,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3Target {
    /// The targeted Aave v3 brand
    pub brand: String,
    /// The targeted Aave v3 market
    pub market: Address,
    /// The targeted collateral token.
    pub collateral: TokenWithAddress,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3NetSupplyTarget {
    /// The targeted Aave v3 brand
    pub brand: String,
    /// The targeted Aave v3 market
    pub market: Address,
    /// The targeted collateral token.
    pub collateral: TokenWithAddress,
    /// A list of assets the cross borrow of which is disallowed.
    /// Each borrow of this asset will be deducted from the
    /// supply of the targeted asset, in addition to the borrowed
    /// targeted asset itself, in order to calculate the net supply.
    pub blacklisted_cross_borrow_collaterals: Vec<TokenWithAddress>,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ProcessedCampaignTargetPayload {
    Empty,
    #[serde(rename_all = "camelCase")]
    AmmPoolLiquidity(AmmPoolWithId),
    #[serde(rename_all = "camelCase")]
    LiquityV2Debt(LiquityV2Target),
    #[serde(rename_all = "camelCase")]
    LiquityV2StabilityPool(LiquityV2Target),
    #[serde(rename_all = "camelCase")]
    GmxV1Liquidity {
        /// The targeted GMX v1 brand
        brand: String,
    },
    #[serde(rename_all = "camelCase")]
    AaveV3Supply(AaveV3Target),
    #[serde(rename_all = "camelCase")]
    AaveV3Borrow(AaveV3Target),
    #[serde(rename_all = "camelCase")]
    AaveV3NetSupply(AaveV3NetSupplyTarget),
    #[serde(rename_all = "camelCase")]
    AaveV3BridgeAndSupply {
        /// The targeted bridge brand
        bridge_brand: String,
        /// The targeted Aave v3 brand
        aave_v3_brand: String,
        /// The targeted Aave v3 market
        aave_v3_market: Address,
        /// The targeted Aave v3 collateral
        aave_v3_collateral: TokenWithAddress,
        #[schema(value_type = String, example = "50000000")]
        /// The boosting factor in ppm for bridge-and-supply weights
        boosting_factor: Option<SerdeU256>,
    },
    #[serde(rename_all = "camelCase")]
    HoldFungibleAsset {
        /// The targeted asset
        asset: TokenWithAddress,
    },
    #[serde(rename_all = "camelCase")]
    AmmPoolNetSwapVolume {
        /// The targeted AMM pool
        amm_pool: AmmPoolWithId,
        /// The targeted token
        target_token: TokenWithAddress,
    },
    #[serde(rename_all = "camelCase")]
    Odyssey {
        /// The targeted brand
        brand: String,
        /// The targeted strategy id
        strategy_id: i32,
        /// The targeted asset
        asset: TokenWithAddress,
    },
    #[serde(rename_all = "camelCase")]
    ChateauNetMint {
        /// The targeted brand
        brand: String,
    },
    #[serde(rename_all = "camelCase")]
    Turtle {
        /// The product's id
        product_id: String,
        /// The opportunity's id
        opportunity_id: String,
        /// The opportunity's name
        name: String,
        /// The opportunity's description
        description: String,
        /// The opportunity's icon URL
        icon_url: String,
        /// The opportunity's incentives
        incentives: Vec<TurtleIncentive>,
        /// The opportunity's performance fee
        performance_fee: Option<f64>,
        /// The opportunity's management fee
        management_fee: Option<f64>,
        /// The opportunity's deposit fee
        deposit_fee: Option<f64>,
        /// The opportunity's withdrawal fee
        withdrawal_fee: Option<f64>,
    },
    YieldSeeker,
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
#[serde(rename_all = "camelCase")]
pub struct ProcessedReward {
    /// The reward token
    #[serde(flatten)]
    pub asset: TokenWithAddress,
    #[schema(value_type = String, example = "10000000")]
    /// The reward total amount
    pub amount: SerdeU256,
    /// The reward asset USD price
    pub usd_price: Option<f64>,
    #[schema(value_type = String, example = "50000000")]
    /// The reward remaining amount
    pub remaining: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedRewards {
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The daily USD amount distributed
    pub daily_usd: Option<f64>,
    /// The distributed tokens
    pub assets: Vec<ProcessedReward>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedFixedPoints {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, example = "50000000")]
    /// The daily points amount distributed per 1k of capital provided
    pub daily_per_1k: Option<f64>,
    #[schema(value_type = String, example = "50000000")]
    /// The total amount of distributed points
    pub amount: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ProcessedBoosting {
    #[serde(rename_all = "camelCase")]
    LiquidityLand {
        /// The Liquidity Land endpoint listing the boosted accounts
        endpoint: String,
        /// The boosted multipliers applied to base positions
        multiplier: f64,
    },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedDynamicPoints {
    #[schema(value_type = String, example = "50000000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The daily points amount distributed per 1k of capital provided
    pub daily_per_1k: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = String, example = "50000000")]
    /// How often points are distributed (in seconds)
    pub distribution_interval_seconds: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The boosting configuration, if any
    pub boosting: Option<ProcessedBoosting>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum ProcessedCampaignDistributables {
    Rewards(ProcessedRewards),
    FixedPoints(ProcessedFixedPoints),
    DynamicPoints(ProcessedDynamicPoints),
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedChildCampaign {
    #[schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001")]
    /// The campaign id
    id: String,
    /// Start timestamp
    from: DateTime<Utc>,
    /// End timestamp
    to: DateTime<Utc>,
    /// Creation timestamp
    created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Last snapshot timestamp
    snapshotted_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's specification
    specification: Option<SpecificationWithKpiMeasurement>,
    /// The campaign's distributables (rewards or points)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(flatten)]
    distributables: Option<ProcessedCampaignDistributables>,
    target: ProcessedCampaignTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's APR
    apr: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Total unique addresses that received rewards in the campaign
    accounts_incentivized: Option<i32>,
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
    id: String,
    /// Start timestamp
    from: DateTime<Utc>,
    /// End timestamp
    to: DateTime<Utc>,
    /// Creation timestamp
    created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Last snapshot timestamp
    snapshotted_at: Option<DateTime<Utc>>,
    /// The campaign's target
    target: ProcessedCampaignTarget,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's specification
    specification: Option<SpecificationWithKpiMeasurement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// If this represents a campaign group, it tells whether a KPI is present
    /// in at least one of the grouped campaigns or not
    has_kpi: Option<bool>,
    /// The campaign's distributables (rewards or points)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(flatten)]
    distributables: Option<ProcessedCampaignDistributables>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's APR
    apr: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's target USD TVL
    usd_tvl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Total unique addresses that received rewards in the campaign
    accounts_incentivized: Option<i32>,
    /// If this represents a campaign groups, the children making up the group
    children: Option<Vec<ProcessedChildCampaign>>,
}

#[derive(Deserialize, IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct TvlRangeQuery {
    /// The lower range of the TVL filter.
    pub tvl_from: f64,
    /// The upper range of the TVL filter.
    pub tvl_to: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignsResponse {
    /// The campaigns
    pub campaigns: Vec<ProcessedCampaign>,
    /// The total amount of items
    pub total_items: i64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignResponse {
    /// The campaign
    pub campaign: ProcessedCampaign,
}

/// Gets a single Metrom campaign by chain type, chain id and id.
///
/// Gets the Metrom campaign that lives on the given chain and has the given id, if any.
#[utoipa::path(
    get,
    operation_id = "get-campaign-v3",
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
    id: String,
) -> Result<impl Reply, Rejection> {
    let campaign = if id.starts_with("turtle") {
        let turtle = unwrap_or_api_error!(
            call_context.turtle.as_ref(),
            StatusCode::BAD_REQUEST,
            "No Turtle client in call context while trying to resolve Turtle campaign with id {}",
            id.clone()
        );
        let maybe_campaign = unwrap_or_api_error!(
            turtle.fetch_opportunity_as_campaign_by_id(id.clone()).await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve Turtle campaign by id {}",
            id.clone()
        );
        unwrap_or_api_error!(
            maybe_campaign,
            StatusCode::NOT_FOUND,
            "Could not find Turtle campaign by id {}",
            id.clone()
        )
    } else if id.starts_with("yield-seeker") {
        let yield_seeker = unwrap_or_api_error!(
            call_context.yield_seeker.as_ref(),
            StatusCode::BAD_REQUEST,
            "No YieldSeeker client in call context while trying to resolve YieldSeeker campaign with id {}",
            id.clone()
        );
        let maybe_campaign = unwrap_or_api_error!(
            yield_seeker.fetch_campaign_by_id(id.clone()).await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve YieldSeeker campaign by id {}",
            id.clone()
        );
        unwrap_or_api_error!(
            maybe_campaign,
            StatusCode::NOT_FOUND,
            "Could not find YieldSeeker campaign by id {}",
            id.clone()
        )
    } else {
        unwrap_or_api_error!(
            call_context
                .db
                .get_campaign_by_id(chain_type, chain_id, id.clone())
                .await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not read campaign with id {} in chain with type {} and id {} from the database",
            id.clone(),
            chain_type,
            chain_id
        )
    };

    let mut processed_campaigns = unwrap_or_api_error!(
        process_campaigns(call_context, vec![campaign]).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not process campaign with id {id} in chain with type {chain_type} and id {chain_id}"
    );

    let processed_campaigns_len = processed_campaigns.len();
    if processed_campaigns_len != 1 {
        api_error!(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Inconsistent number of processed campaigns {processed_campaigns_len}: expected 1 while getting campaign with id {id} in chain with type {chain_type} and id {chain_id}"
        );
    }

    Ok(warp::reply::json(&CampaignResponse {
        campaign: processed_campaigns.pop().unwrap(),
    }))
}

#[derive(Default)]
struct ResolverSelectors {
    tokens: ByChainTypeAndId<HashSet<Address>>,
    amm_pools: ByChainTypeAndId<HashSet<AmmPoolId>>,
}

pub async fn process_campaigns(
    call_context: Arc<CallContext>,
    campaigns: Vec<Campaign>,
) -> anyhow::Result<Vec<ProcessedCampaign>> {
    let mut selectors = ResolverSelectors::default();
    for campaign in &campaigns {
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;

        match campaign.distributables {
            Some(Distributables::Rewards(ref rewards)) => {
                for reward in &rewards.assets {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(reward.asset);
                }
            }
            Some(Distributables::FixedPoints(_))
            | Some(Distributables::DynamicPoints(_))
            | None => {}
        };

        campaign_target_into_selectors(chain_type, chain_id, &campaign.target, &mut selectors);

        if let Some(ref children) = campaign.children {
            for child in children {
                campaign_target_into_selectors(chain_type, chain_id, &child.target, &mut selectors);
            }
        }
    }

    let (tokens, amm_pools) = try_join!(
        call_context
            .resolver
            .resolve_unpriced_tokens(selectors.tokens)
            .map_err(|err| anyhow::anyhow!("Could not resolve tokens: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pools_without_tvl(selectors.amm_pools)
            .map_err(|err| anyhow::anyhow!("Could not resolve AMM pools: {err:?}")),
    )?;

    let mut processed_campaigns = vec![];
    for campaign in campaigns {
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;

        let children = if let Some(ref children) = campaign.children {
            let mut processed_children = vec![];
            for child in children {
                let (distributables, snapshotted_at) = process_distributables(
                    &tokens,
                    chain_type,
                    chain_id,
                    child.from,
                    child.to,
                    child.updated_at,
                    child.snapshotted_at,
                    child.distributables.as_ref(),
                )?;

                processed_children.push(ProcessedChildCampaign {
                    id: child.id.clone(),
                    from: child.from.and_utc(),
                    to: child.to.and_utc(),
                    created_at: child.created_at.and_utc(),
                    snapshotted_at: snapshotted_at.map(|time| time.and_utc()),
                    specification: child.specification.clone(),
                    distributables,
                    target: process_target(
                        chain_type,
                        chain_id,
                        child.target.clone(),
                        &tokens,
                        &amm_pools,
                    )?,
                    apr: child.apr,
                    accounts_incentivized: child.accounts_incentivized,
                });
            }
            Some(processed_children)
        } else {
            None
        };

        let (distributables, snapshotted_at) = process_distributables(
            &tokens,
            chain_type,
            chain_id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.snapshotted_at,
            campaign.distributables.as_ref(),
        )?;

        processed_campaigns.push(ProcessedCampaign {
            chain_type,
            chain_id,
            id: campaign.id,
            from: campaign.from.and_utc(),
            to: campaign.to.and_utc(),
            created_at: campaign.created_at.and_utc(),
            snapshotted_at: snapshotted_at.map(|time| time.and_utc()),
            target: process_target(chain_type, chain_id, campaign.target, &tokens, &amm_pools)?,
            specification: campaign.specification,
            has_kpi: campaign.has_kpi,
            distributables,
            apr: campaign.apr,
            usd_tvl: campaign.usd_tvl,
            accounts_incentivized: campaign.accounts_incentivized,
            children,
        });
    }

    Ok(processed_campaigns)
}

fn campaign_target_into_selectors(
    chain_type: ChainType,
    chain_id: i32,
    target: &ExtendedCampaignTarget,
    selectors: &mut ResolverSelectors,
) {
    match target {
        ExtendedCampaignTarget::Base(target) => match target {
            CampaignTarget::AmmPoolLiquidity(target)
            | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(target) => {
                nested_entry_or_default!(selectors.amm_pools, chain_type, chain_id)
                    .insert(target.pool);
            }
            CampaignTarget::LiquityV2Debt(target)
            | CampaignTarget::LiquityV2StabilityPool(target) => {
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(target.collateral);
            }
            CampaignTarget::GmxV1Liquidity(_) | CampaignTarget::Empty(_) => {
                // do nothing
            }
            CampaignTarget::AaveV3Supply(target) | CampaignTarget::AaveV3Borrow(target) => {
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(target.collateral);
            }
            CampaignTarget::AaveV3NetSupply(target) => {
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(target.collateral);
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .extend(target.blacklisted_cross_borrow_collaterals.iter().copied());
            }
            CampaignTarget::AaveV3BridgeAndSupply(target) => {
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(target.aave_v3_collateral);
            }
            CampaignTarget::HoldFungibleAsset(target) => {
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(target.asset);
            }
            CampaignTarget::Odyssey(target) => {
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(target.asset);
            }
        },
        ExtendedCampaignTarget::AmmPoolNetSwapVolume {
            pool_id,
            token_address,
        } => {
            nested_entry_or_default!(selectors.amm_pools, chain_type, chain_id).insert(*pool_id);
            nested_entry_or_default!(selectors.tokens, chain_type, chain_id).insert(*token_address);
        }
        ExtendedCampaignTarget::ChateauNetMint { .. } => {}
        ExtendedCampaignTarget::Turtle { .. } => {}
        ExtendedCampaignTarget::YieldSeeker => {}
    };
}

// TODO: when implementing cross-chain campaigns this should come
// directly from the pool, it won't necessarily be the same as the
// campaign's chain id
fn process_target(
    chain_type: ChainType,
    chain_id: i32,
    target: ExtendedCampaignTarget,
    tokens: &ByChainTypeAndId<HashMap<Address, Token>>,
    amm_pools: &ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>>,
) -> anyhow::Result<ProcessedCampaignTarget> {
    let payload = match target {
        ExtendedCampaignTarget::Base(target) => match target {
            CampaignTarget::AmmPoolLiquidity(target)
            | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(target) => {
                let pool = target.pool;
                let mut base = get_nested!(
                    amm_pools,
                    chain_type,
                    chain_id,
                    pool
                ).with_context(||
                    format!("Could not find resolved AMM pool with id {pool} in chain with type {chain_type} and id {chain_id}"
                ))?.clone();

                if base.dex == "curve-ebusd-usdc-pool" {
                    base.dex = "curve".into()
                }

                ProcessedCampaignTargetPayload::AmmPoolLiquidity(AmmPoolWithId { base, id: pool })
            }
            CampaignTarget::LiquityV2Debt(target) => {
                ProcessedCampaignTargetPayload::LiquityV2Debt(LiquityV2Target {
                    brand: target.brand,
                    collateral: resolve_token_with_address(
                        tokens,
                        chain_type,
                        chain_id,
                        target.collateral,
                    )?,
                })
            }
            CampaignTarget::LiquityV2StabilityPool(target) => {
                ProcessedCampaignTargetPayload::LiquityV2StabilityPool(LiquityV2Target {
                    brand: target.brand,
                    collateral: resolve_token_with_address(
                        tokens,
                        chain_type,
                        chain_id,
                        target.collateral,
                    )?,
                })
            }
            CampaignTarget::GmxV1Liquidity(target) => {
                ProcessedCampaignTargetPayload::GmxV1Liquidity {
                    brand: target.brand.clone(),
                }
            }
            CampaignTarget::Empty(_) => ProcessedCampaignTargetPayload::Empty,
            CampaignTarget::AaveV3Supply(target) => {
                ProcessedCampaignTargetPayload::AaveV3Supply(AaveV3Target {
                    brand: target.brand,
                    market: target.market,
                    collateral: resolve_token_with_address(
                        tokens,
                        chain_type,
                        chain_id,
                        target.collateral,
                    )?,
                })
            }
            CampaignTarget::AaveV3Borrow(target) => {
                ProcessedCampaignTargetPayload::AaveV3Borrow(AaveV3Target {
                    brand: target.brand,
                    market: target.market,
                    collateral: resolve_token_with_address(
                        tokens,
                        chain_type,
                        chain_id,
                        target.collateral,
                    )?,
                })
            }
            CampaignTarget::AaveV3NetSupply(target) => {
                let mut resolved_blacklisted_cross_borrow_collaterals = vec![];
                for address in target.blacklisted_cross_borrow_collaterals {
                    resolved_blacklisted_cross_borrow_collaterals.push(resolve_token_with_address(
                        tokens, chain_type, chain_id, address,
                    )?)
                }

                ProcessedCampaignTargetPayload::AaveV3NetSupply(AaveV3NetSupplyTarget {
                    brand: target.brand,
                    market: target.market,
                    collateral: resolve_token_with_address(
                        tokens,
                        chain_type,
                        chain_id,
                        target.collateral,
                    )?,
                    blacklisted_cross_borrow_collaterals:
                        resolved_blacklisted_cross_borrow_collaterals,
                })
            }
            CampaignTarget::AaveV3BridgeAndSupply(target) => {
                ProcessedCampaignTargetPayload::AaveV3BridgeAndSupply {
                    bridge_brand: target.bridge_brand,
                    aave_v3_brand: target.aave_v3_brand,
                    aave_v3_market: target.aave_v3_market,
                    aave_v3_collateral: resolve_token_with_address(
                        tokens,
                        chain_type,
                        chain_id,
                        target.aave_v3_collateral,
                    )?,
                    boosting_factor: target.boosting_factor.map(|factor| factor.into()),
                }
            }
            CampaignTarget::HoldFungibleAsset(target) => {
                ProcessedCampaignTargetPayload::HoldFungibleAsset {
                    asset: resolve_token_with_address(tokens, chain_type, chain_id, target.asset)?,
                }
            }
            CampaignTarget::Odyssey(target) => ProcessedCampaignTargetPayload::Odyssey {
                brand: target.brand,
                strategy_id: target.strategy_id,
                asset: resolve_token_with_address(tokens, chain_type, chain_id, target.asset)?,
            },
        },
        ExtendedCampaignTarget::AmmPoolNetSwapVolume {
            pool_id,
            token_address,
        } => {
            let mut base = get_nested!(
                amm_pools,
                chain_type,
                chain_id,
                pool_id
            ).with_context(||
                format!("Could not find resolved AMM pool with id {pool_id} in chain with type {chain_type} and id {chain_id}"
            ))?.clone();

            if base.dex == "curve-ebusd-usdc-pool" {
                base.dex = "curve".into()
            }

            ProcessedCampaignTargetPayload::AmmPoolNetSwapVolume {
                amm_pool: AmmPoolWithId { id: pool_id, base },
                target_token: resolve_token_with_address(
                    tokens,
                    chain_type,
                    chain_id,
                    token_address,
                )?,
            }
        }
        ExtendedCampaignTarget::ChateauNetMint { brand } => {
            ProcessedCampaignTargetPayload::ChateauNetMint { brand }
        }
        ExtendedCampaignTarget::Turtle {
            product_id,
            opportunity_id,
            name,
            description,
            icon_url,
            incentives,
            performance_fee,
            management_fee,
            deposit_fee,
            withdrawal_fee,
        } => ProcessedCampaignTargetPayload::Turtle {
            product_id,
            opportunity_id,
            name,
            description,
            icon_url,
            incentives,
            performance_fee,
            management_fee,
            deposit_fee,
            withdrawal_fee,
        },
        ExtendedCampaignTarget::YieldSeeker => ProcessedCampaignTargetPayload::YieldSeeker,
    };

    Ok(ProcessedCampaignTarget {
        chain_type,
        chain_id,
        payload,
    })
}

#[allow(clippy::too_many_arguments)]
fn process_distributables(
    tokens: &ByChainTypeAndId<HashMap<Address, Token>>,
    chain_type: ChainType,
    chain_id: i32,
    from: NaiveDateTime,
    to: NaiveDateTime,
    updated_at: Option<NaiveDateTime>,
    snapshotted_at: Option<NaiveDateTime>,
    distributables: Option<&Distributables>,
) -> anyhow::Result<(
    Option<ProcessedCampaignDistributables>,
    Option<NaiveDateTime>,
)> {
    let full_duration = (to - from).num_seconds();
    let full_duration: U256 = full_duration
        .try_into()
        .context("Could not convert full duration")?;
    let now = Utc::now().timestamp();
    let campaign_from_unix = from.and_utc().timestamp();
    let campaign_to_unix = to.and_utc().timestamp();
    let remaining_duration: U256 = if now < campaign_from_unix {
        campaign_to_unix - campaign_from_unix
    } else if campaign_from_unix <= now && now < campaign_to_unix {
        campaign_to_unix - now
    } else {
        0
    }
    .try_into()
    .context("Could not convert remaining duration")?;

    Ok(match distributables {
        Some(Distributables::Rewards(rewards)) => {
            let mut assets = vec![];
            for reward in &rewards.assets {
                assets.push(ProcessedReward {
                    asset: resolve_token_with_address(tokens, chain_type, chain_id, reward.asset)?,
                    amount: reward.amount.into(),
                    usd_price: reward.usd_price,
                    remaining: (reward.amount * remaining_duration / full_duration).into(),
                });
            }

            (
                Some(ProcessedCampaignDistributables::Rewards(ProcessedRewards {
                    daily_usd: rewards.daily_usd,
                    assets,
                })),
                snapshotted_at,
            )
        }
        Some(Distributables::FixedPoints(points)) => (
            Some(ProcessedCampaignDistributables::FixedPoints(
                ProcessedFixedPoints {
                    daily_per_1k: points.daily_per_1k,
                    amount: points.amount.into(),
                },
            )),
            updated_at,
        ),
        Some(Distributables::DynamicPoints(points)) => (
            Some(ProcessedCampaignDistributables::DynamicPoints(
                ProcessedDynamicPoints {
                    daily_per_1k: points.daily_per_1k,
                    distribution_interval_seconds: points.distribution_interval_seconds,
                    boosting: points.boosting.as_ref().map(|boosting| match boosting {
                        Boosting::LiquidityLand {
                            endpoint,
                            multiplier,
                        } => ProcessedBoosting::LiquidityLand {
                            endpoint: endpoint.clone(),
                            multiplier: *multiplier,
                        },
                    }),
                },
            )),
            updated_at,
        ),
        None => (None, None),
    })
}

fn resolve_token_with_address(
    tokens: &ByChainTypeAndId<HashMap<Address, Token>>,
    chain_type: ChainType,
    chain_id: i32,
    address: Address,
) -> anyhow::Result<TokenWithAddress> {
    let resolved = get_nested!(
        tokens,
        chain_type,
        chain_id,
        address
    ).with_context(|| format!(
        "Could not find resolved token with address {address} in chain with type {chain_type} and id {chain_id}",
    ))?;
    Ok(TokenWithAddress {
        address,
        decimals: resolved.decimals,
        symbol: resolved.symbol.clone(),
        name: resolved.name.clone(),
    })
}
