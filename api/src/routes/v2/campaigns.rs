pub mod points;
pub mod rewards;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anyhow::Context;
use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use chrono::{DateTime, NaiveDateTime, Utc};
use futures::TryFutureExt;
use metrom_commons::{
    get_nested,
    http::ApiError,
    nested_entry_or_default,
    types::{
        ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId,
        campaign_target::CampaignTarget, chain_scoped_address::ChainScopedAddress,
        chain_type::ChainType, serde::SerdeU256,
    },
};
use metrom_resolver_client::{AmmPool, Erc4626Vault, Token, TokenDetails};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::try_join;
use utoipa::{IntoParams, ToSchema};

use crate::{
    db::campaigns::{
        AugmentedSpecification, Boosting, Campaign, Distributables, ExtendedCampaignTarget,
        ItemCampaign, TurtleIncentive,
    },
    types::{
        call_context::CallContext,
        utoipa::{
            AmmPoolWithId, ApiAmmPool, ApiErc4626Vault, ApiTokenDetails, ApiTokenWithAddress,
        },
    },
};

const MAX_PAGE_SIZE: i32 = 20;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2Target {
    /// The targeted Liquity v2 brand
    pub brand: String,
    /// The targeted collateral token.
    pub collateral: ApiTokenWithAddress,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3Target {
    /// The targeted Aave v3 brand
    pub brand: String,
    /// The targeted Aave v3 market
    pub market: ChainScopedAddress,
    /// The targeted collateral token.
    pub collateral: ApiTokenWithAddress,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3NetSupplyTarget {
    /// The targeted Aave v3 brand
    pub brand: String,
    /// The targeted Aave v3 market
    pub market: ChainScopedAddress,
    /// The targeted collateral token.
    pub collateral: ApiTokenWithAddress,
    /// A list of assets the cross borrow of which is disallowed.
    /// Each borrow of this asset will be deducted from the
    /// supply of the targeted asset, in addition to the borrowed
    /// targeted asset itself, in order to calculate the net supply.
    pub blacklisted_cross_borrow_collaterals: Vec<ApiTokenWithAddress>,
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
    HoldFungibleAsset {
        /// The targeted asset
        asset: ApiTokenWithAddress,
    },
    #[serde(rename_all = "camelCase")]
    AmmPoolNetSwapVolume {
        /// The targeted AMM pool
        amm_pool: AmmPoolWithId,
        /// The targeted token
        target_token: ApiTokenWithAddress,
    },
    #[serde(rename_all = "camelCase")]
    Odyssey {
        /// The targeted brand
        brand: String,
        /// The targeted strategy id
        strategy_id: i32,
        /// The targeted asset
        asset: ApiTokenWithAddress,
    },
    #[serde(rename_all = "camelCase")]
    Erc4626Vault {
        /// The targeted brand (e.g. "yearn")
        brand: String,
        /// The targeted vault
        vault: ApiErc4626Vault,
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
    #[serde(rename_all = "camelCase")]
    Afx {
        /// The vault's on-chain address
        vault_address: String,
        /// The vault's name
        name: String,
        /// The vault's management fee
        management_fee: Option<f64>,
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
    pub asset: ApiTokenWithAddress,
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
pub struct ProcessedItemCampaign {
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
    specification: Option<AugmentedSpecification>,
    /// The campaign's distributables (rewards or points)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(flatten)]
    distributables: Option<ProcessedCampaignDistributables>,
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
    specification: Option<AugmentedSpecification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// If this represents a campaign group, it tells the amount of items in it
    opportunities_amount: Option<i64>,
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

#[derive(Deserialize, IntoParams, ToSchema)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetCampaignQuery {
    /// Whether to aggregate same-target campaigns together. The default value is true.
    pub aggregate: Option<bool>,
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
/// In case the campaign has shared targets with others, this will return the aggregate
/// for all campaigns sharing that target.
#[utoipa::path(
    get,
    operation_id = "get-campaign-v2",
    path = "/campaigns/{chainType}/{chainId}/{id}",
    tag = "Campaigns",
    params(
        ("chainType" = ChainType, Path, description = "The type of the chain where the campaign lives on."),
        ("chainId" = i32, Path, description = "The id of the chain where the campaign lives on."),
        ("id" = String, Path, description = "The id of the campaign."),
        GetCampaignQuery,
    ),
    responses(
        (status = 200, description = "The campaign that lives on the given chain and has the given id.", body = CampaignResponse)
    )
)]
pub async fn get_campaign(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, id)): Path<(ChainType, i32, String)>,
    AxumQuery(query): AxumQuery<GetCampaignQuery>,
) -> Result<Json<CampaignResponse>, ApiError> {
    let campaign = if id.starts_with("turtle") {
        let turtle = call_context.turtle.as_ref().ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "No Turtle client in call context while trying to resolve Turtle campaign with id {id}"
            ),
            cause: None,
        })?;
        let maybe_campaign = turtle
            .fetch_opportunity_as_campaign_by_id(id.clone())
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("Could not resolve Turtle campaign by id {id}"),
                cause: Some(cause),
            })?;
        maybe_campaign.ok_or_else(|| ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("Could not find Turtle campaign by id {id}"),
            cause: None,
        })?
    } else if id.starts_with("afx") {
        let afx = call_context.afx.as_ref().ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "No AFX client in call context while trying to resolve AFX campaign with id {id}"
            ),
            cause: None,
        })?;
        let maybe_campaign = afx
            .fetch_vault_as_campaign_by_id(id.clone())
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("Could not resolve AFX campaign by id {id}"),
                cause: Some(cause),
            })?;
        maybe_campaign.ok_or_else(|| ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("Could not find AFX campaign by id {id}"),
            cause: None,
        })?
    } else if id.starts_with("yield-seeker") {
        let yield_seeker = call_context.yield_seeker.as_ref().ok_or_else(|| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "No YieldSeeker client in call context while trying to resolve YieldSeeker campaign with id {id}"
            ),
            cause: None,
        })?;
        let maybe_campaign = yield_seeker
            .fetch_campaign_by_id(id.clone())
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!("Could not resolve YieldSeeker campaign by id {id}"),
                cause: Some(cause),
            })?;
        maybe_campaign.ok_or_else(|| ApiError {
            status: StatusCode::NOT_FOUND,
            message: format!("Could not find YieldSeeker campaign by id {id}"),
            cause: None,
        })?
    } else {
        call_context
            .db
            .get_campaign_by_id(
                chain_type,
                chain_id,
                id.clone(),
                query.aggregate.unwrap_or(true),
            )
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not read campaign with id {id} in chain with type {chain_type} and id {chain_id} from the database"
                ),
                cause: Some(cause),
            })?
    };

    let mut processed_campaigns = process_campaigns(call_context, vec![campaign])
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not process campaign with id {id} in chain with type {chain_type} and id {chain_id}"
            ),
            cause: Some(cause),
        })?;

    let processed_campaigns_len = processed_campaigns.len();
    if processed_campaigns_len != 1 {
        return Err(ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Inconsistent number of processed campaigns {processed_campaigns_len}: expected 1 while getting campaign with id {id} in chain with type {chain_type} and id {chain_id}"
            ),
            cause: None,
        });
    }

    Ok(Json(CampaignResponse {
        campaign: processed_campaigns.pop().unwrap(),
    }))
}

#[derive(Default)]
struct ResolverSelectors {
    tokens: ByChainTypeAndId<HashSet<Address>>,
    amm_pools: ByChainTypeAndId<HashSet<AmmPoolId>>,
    erc4626s: ByChainTypeAndId<HashMap<String, HashSet<Address>>>,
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

        match &campaign.target {
            ExtendedCampaignTarget::Base(target) => match target {
                CampaignTarget::AmmPoolLiquidity(target) => {
                    nested_entry_or_default!(selectors.amm_pools, chain_type, chain_id)
                        .insert(target.pool);
                }
                CampaignTarget::LiquityV2Debt(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.0.collateral);
                }
                CampaignTarget::LiquityV2StabilityPool(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.0.collateral);
                }
                CampaignTarget::GmxV1Liquidity(_) | CampaignTarget::Empty(_) => {
                    // do nothing
                }
                CampaignTarget::AaveV3Supply(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.0.collateral);
                }
                CampaignTarget::AaveV3Borrow(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.0.collateral);
                }
                CampaignTarget::AaveV3NetSupply(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.collateral);
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .extend(target.blacklisted_cross_borrow_collaterals.iter().copied());
                }
                CampaignTarget::HoldFungibleAsset(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.asset);
                }
                CampaignTarget::Odyssey(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.asset);
                }
                CampaignTarget::Erc4626Vault(target) => {
                    nested_entry_or_default!(
                        selectors.erc4626s,
                        chain_type,
                        chain_id,
                        target.brand.clone()
                    )
                    .insert(target.vault);
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.vault);
                }
            },
            ExtendedCampaignTarget::AmmPoolNetSwapVolume {
                pool_id,
                token_address,
            } => {
                nested_entry_or_default!(selectors.amm_pools, chain_type, chain_id)
                    .insert(*pool_id);
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(*token_address);
            }
            ExtendedCampaignTarget::ChateauNetMint { .. } => {}
            ExtendedCampaignTarget::Turtle { .. } => {}
            ExtendedCampaignTarget::Afx { .. } => {}
            ExtendedCampaignTarget::YieldSeeker => {}
        };
    }

    let (tokens, token_details, amm_pools, erc4626_vaults) = try_join!(
        call_context
            .resolver
            .resolve_unpriced_tokens(selectors.tokens.clone())
            .map_err(|err| anyhow::anyhow!("Could not resolve tokens: {err:?}")),
        call_context
            .resolver
            .resolve_token_details(selectors.tokens)
            .map_err(|err| anyhow::anyhow!("Could not resolve token details: {err:?}")),
        call_context
            .resolver
            .resolve_amm_pools_without_tvl(selectors.amm_pools)
            .map_err(|err| anyhow::anyhow!("Could not resolve AMM pools: {err:?}")),
        call_context
            .resolver
            .resolve_erc4626_vaults(selectors.erc4626s)
            .map_err(|err| anyhow::anyhow!("Could not resolve ERC4626 vaults: {err:?}")),
    )?;

    let mut processed_campaigns = vec![];
    for campaign in campaigns {
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;

        let (distributables, snapshotted_at) = match process_distributables(
            &tokens,
            &token_details,
            chain_type,
            chain_id,
            campaign.updated_at,
            campaign.snapshotted_at,
            campaign.distributables.as_ref(),
        ) {
            Ok(processed) => processed,
            Err(err) => {
                tracing::warn!(
                    "Could not process distributables of campaign {} on chain with type {chain_type} and id {chain_id}, omitting it from the response: {err:?}",
                    campaign.id
                );
                continue;
            }
        };

        let target = match process_target(
            chain_type,
            chain_id,
            campaign.target,
            &tokens,
            &token_details,
            &amm_pools,
            &erc4626_vaults,
        ) {
            Ok(target) => target,
            Err(err) => {
                tracing::warn!(
                    "Could not process target of campaign {} on chain with type {chain_type} and id {chain_id}, omitting it from the response: {err:?}",
                    campaign.id
                );
                continue;
            }
        };

        processed_campaigns.push(ProcessedCampaign {
            chain_type,
            chain_id,
            id: campaign.id,
            from: campaign.from.and_utc(),
            to: campaign.to.and_utc(),
            created_at: campaign.created_at.and_utc(),
            snapshotted_at: snapshotted_at.map(|time| time.and_utc()),
            target,
            specification: campaign.specification,
            opportunities_amount: campaign.opportunities_amount,
            has_kpi: campaign.has_kpi,
            distributables,
            apr: campaign.apr,
            usd_tvl: campaign.usd_tvl,
            accounts_incentivized: campaign.accounts_incentivized,
        });
    }

    Ok(processed_campaigns)
}

pub async fn process_campaign_items(
    chain_type: ChainType,
    chain_id: i32,
    call_context: Arc<CallContext>,
    campaigns: Vec<ItemCampaign>,
) -> anyhow::Result<Vec<ProcessedItemCampaign>> {
    let mut selectors = ResolverSelectors::default();
    for campaign in &campaigns {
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
    }

    let (tokens, token_details) = futures::try_join!(
        call_context
            .resolver
            .resolve_unpriced_tokens(selectors.tokens.clone()),
        call_context
            .resolver
            .resolve_token_details(selectors.tokens),
    )
    .context("Could not resolve tokens")?;

    let mut processed_campaigns = vec![];
    for campaign in campaigns {
        let (distributables, snapshotted_at) = process_distributables(
            &tokens,
            &token_details,
            chain_type,
            chain_id,
            campaign.updated_at,
            campaign.snapshotted_at,
            campaign.distributables.as_ref(),
        )?;

        processed_campaigns.push(ProcessedItemCampaign {
            id: campaign.id,
            from: campaign.from.and_utc(),
            to: campaign.to.and_utc(),
            created_at: campaign.created_at.and_utc(),
            snapshotted_at: snapshotted_at.map(|time| time.and_utc()),
            specification: campaign.specification,
            distributables,
            apr: campaign.apr,
            accounts_incentivized: campaign.accounts_incentivized,
        });
    }

    Ok(processed_campaigns)
}

// TODO: when implementing cross-chain campaigns this should come
// directly from the pool, it won't necessarily be the same as the
// campaign's chain id
fn process_target(
    chain_type: ChainType,
    chain_id: i32,
    target: ExtendedCampaignTarget,
    tokens: &ByChainTypeAndId<HashMap<Address, Token>>,
    token_details: &ByChainTypeAndId<HashMap<Address, TokenDetails>>,
    amm_pools: &ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>>,
    erc4626_vaults: &ByChainTypeAndId<HashMap<String, HashMap<Address, Erc4626Vault>>>,
) -> anyhow::Result<ProcessedCampaignTarget> {
    let payload = match target {
        ExtendedCampaignTarget::Base(target) => match target {
            CampaignTarget::AmmPoolLiquidity(target) => {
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

                ProcessedCampaignTargetPayload::AmmPoolLiquidity(AmmPoolWithId {
                    base: ApiAmmPool::from_resolver(chain_type, base),
                    id: ChainScopedAddress::new(chain_type, pool),
                })
            }
            CampaignTarget::LiquityV2Debt(target) => {
                ProcessedCampaignTargetPayload::LiquityV2Debt(LiquityV2Target {
                    brand: target.0.brand,
                    collateral: resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        target.0.collateral,
                    )?,
                })
            }
            CampaignTarget::LiquityV2StabilityPool(target) => {
                ProcessedCampaignTargetPayload::LiquityV2StabilityPool(LiquityV2Target {
                    brand: target.0.brand,
                    collateral: resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        target.0.collateral,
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
                    brand: target.0.brand,
                    market: ChainScopedAddress::new(chain_type, target.0.market),
                    collateral: resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        target.0.collateral,
                    )?,
                })
            }
            CampaignTarget::AaveV3Borrow(target) => {
                ProcessedCampaignTargetPayload::AaveV3Borrow(AaveV3Target {
                    brand: target.0.brand,
                    market: ChainScopedAddress::new(chain_type, target.0.market),
                    collateral: resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        target.0.collateral,
                    )?,
                })
            }
            CampaignTarget::AaveV3NetSupply(target) => {
                let mut resolved_blacklisted_cross_borrow_collaterals = vec![];
                for address in target.blacklisted_cross_borrow_collaterals {
                    resolved_blacklisted_cross_borrow_collaterals.push(resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        address,
                    )?)
                }

                ProcessedCampaignTargetPayload::AaveV3NetSupply(AaveV3NetSupplyTarget {
                    brand: target.brand,
                    market: ChainScopedAddress::new(chain_type, target.market),
                    collateral: resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        target.collateral,
                    )?,
                    blacklisted_cross_borrow_collaterals:
                        resolved_blacklisted_cross_borrow_collaterals,
                })
            }
            CampaignTarget::HoldFungibleAsset(target) => {
                ProcessedCampaignTargetPayload::HoldFungibleAsset {
                    asset: resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        target.asset,
                    )?,
                }
            }
            CampaignTarget::Odyssey(target) => ProcessedCampaignTargetPayload::Odyssey {
                brand: target.brand,
                strategy_id: target.strategy_id,
                asset: resolve_token_with_address(
                    tokens,
                    token_details,
                    chain_type,
                    chain_id,
                    target.asset,
                )?,
            },
            CampaignTarget::Erc4626Vault(target) => {
                let resolved = get_nested!(
                    erc4626_vaults,
                    chain_type,
                    chain_id,
                    target.brand,
                    target.vault
                ).with_context(|| format!(
                    "Could not find resolved ERC4626 vault with brand {} and address {} in chain with type {} and id {}",
                    target.brand,
                    target.vault,
                    chain_type,
                    chain_id
                ))?;
                ProcessedCampaignTargetPayload::Erc4626Vault {
                    brand: target.brand,
                    vault: ApiErc4626Vault::from_resolver(
                        chain_type,
                        resolved.clone(),
                        get_nested!(token_details, chain_type, chain_id, target.vault).cloned(),
                    ),
                }
            }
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
                amm_pool: AmmPoolWithId {
                    id: ChainScopedAddress::new(chain_type, pool_id),
                    base: ApiAmmPool::from_resolver(chain_type, base),
                },
                target_token: resolve_token_with_address(
                    tokens,
                    token_details,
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
        ExtendedCampaignTarget::Afx {
            vault_address,
            name,
            management_fee,
        } => ProcessedCampaignTargetPayload::Afx {
            vault_address,
            name,
            management_fee,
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
    token_details: &ByChainTypeAndId<HashMap<Address, TokenDetails>>,
    chain_type: ChainType,
    chain_id: i32,
    updated_at: Option<NaiveDateTime>,
    snapshotted_at: Option<NaiveDateTime>,
    distributables: Option<&Distributables>,
) -> anyhow::Result<(
    Option<ProcessedCampaignDistributables>,
    Option<NaiveDateTime>,
)> {
    Ok(match distributables {
        Some(Distributables::Rewards(rewards)) => {
            let mut assets = vec![];
            for reward in &rewards.assets {
                assets.push(ProcessedReward {
                    asset: resolve_token_with_address(
                        tokens,
                        token_details,
                        chain_type,
                        chain_id,
                        reward.asset,
                    )?,
                    amount: reward.amount.into(),
                    usd_price: reward.usd_price,
                    remaining: reward.remaining.into(),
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
    token_details: &ByChainTypeAndId<HashMap<Address, TokenDetails>>,
    chain_type: ChainType,
    chain_id: i32,
    address: Address,
) -> anyhow::Result<ApiTokenWithAddress> {
    let resolved = get_nested!(
        tokens,
        chain_type,
        chain_id,
        address
    ).with_context(|| format!(
        "Could not find resolved token with address {address} in chain with type {chain_type} and id {chain_id}",
    ))?;
    let details = get_nested!(token_details, chain_type, chain_id, address)
        .cloned()
        .map(|details| ApiTokenDetails::from_resolver(chain_type, details));
    Ok(ApiTokenWithAddress {
        address: ChainScopedAddress::new(chain_type, address),
        decimals: resolved.decimals,
        symbol: resolved.symbol.clone(),
        name: resolved.name.clone(),
        details,
    })
}
