use std::{
    collections::{HashMap, HashSet},
    i32,
    sync::Arc,
};

use alloy::primitives::{B256, U256};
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
    utils::decode_vector_query,
};
use metrom_resolver_client::{AmmPool, Token, TokenWithAddress};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::try_join;
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    constants::MAX_APR,
    db::campaigns::{
        Campaign, CampaignFilters, CampaignStatus, Distributables, ExtendedCampaignTarget, PaginatedCampaigns, PointCampaignsOrderBy, RewardCampaignsOrderBy, SpecificationWithKpiMeasurement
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
    AaveV3NetSupply(AaveV3Target),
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
        boosting_factor: SerdeU256,
    },
    #[serde(rename_all = "camelCase")]
    HoldFungibleAsset {
        /// The targeted asset address
        asset: TokenWithAddress,
        /// A list of asset addresses that can represent a staking position for the tracked asset
        staking_assets: Vec<TokenWithAddress>,
    },
    #[serde(rename_all = "camelCase")]
    AmmPoolNetSwapVolume {
        /// The targeted AMM pool
        amm_pool: AmmPoolWithId,
        /// The targeted token
        target_token: TokenWithAddress,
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
    /// The daily USD amount distributed
    pub daily_usd: Option<f64>,
    /// The distributed tokens
    pub assets: Vec<ProcessedReward>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedFixedPoints {
    #[schema(value_type = String, example = "50000000")]
    /// The daily points amount distributed per 1k of capital provided
    pub daily_per_1k: Option<f64>,
    #[schema(value_type = String, example = "50000000")]
    /// The total amount of distributed points
    pub amount: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedDynamicPoints {
    #[schema(value_type = String, example = "50000000")]
    /// The daily points amount distributed per 1k of capital provided
    pub daily_per_1k: Option<f64>,
    #[schema(value_type = String, example = "50000000")]
    /// How often points are distributed (in seconds)
    pub distribution_interval_seconds: i32,
    /// The multiplier applied to the base position weight
    pub multiplier: f64,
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
pub struct ProcessedCampaign {
    /// The chain type
    chain_type: ChainType,
    /// The chain id
    chain_id: i32,
    #[schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001")]
    /// The campaign id
    id: B256,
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
    /// The campaign's distributables (rewards or points)
    #[serde(flatten)]
    distributables: ProcessedCampaignDistributables,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's APR
    apr: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The campaign's target USD TVL
    usd_tvl: Option<f64>,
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

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetRewardCampaignsQuery {
    /// The page to fetch (this is not 0 based).
    pub page: i32,
    /// The size of the page to fetch.
    pub page_size: i32,
    /// Optionally sorts the results by this parameter.
    pub order_by: Option<RewardCampaignsOrderBy>,
    /// Whether the sorting must be performed in ascending order or not.
    pub asc: Option<bool>,
    /// Optionally filters the campaigns by the chain type where they live in.
    pub chain_types: Option<String>,
    /// Optionally filters the campaigns by the chain where they live in.
    pub chain_ids: Option<String>,
    /// Optionally filters the campaigns by their targeted protocol.
    pub protocols: Option<String>,
    /// Optionally filters the campaigns by their status.
    pub statuses: Option<String>,
    /// Optionally filters the campaigns by their underlying target's TVL.
    #[serde(flatten)]
    pub tvl_range: Option<TvlRangeQuery>,
}

/// Gets reward campaigns.
///
/// Gets all the valid paginated reward campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    operation_id = "get-reward-campaigns-v2",
    path = "/campaigns/rewards",
    tag = "Campaigns",
    params(GetRewardCampaignsQuery),
    responses(
        (status = 200, description = "A list of reward campaigns respecting the given filtering rules.", body = CampaignsResponse)
    )
)]
pub async fn get_reward_campaigns(
    call_context: Arc<CallContext>,
    query: GetRewardCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    if query.page <= 0 {
        api_error!(StatusCode::BAD_REQUEST, "Negative page size given");
    }

    if query.page_size > MAX_PAGE_SIZE {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid page size {} given: can't be more than {}",
            query.page_size,
            MAX_PAGE_SIZE
        );
    };

    macro_rules! parse_vector_query {
        ($query:expr, $error_log:expr) => {
            if let Some(query) = $query {
                Some(
                    unwrap_or_api_error!(
                        decode_vector_query(query),
                        StatusCode::BAD_REQUEST,
                        $error_log
                    )
                    .into_iter()
                    .collect(),
                )
            } else {
                None
            }
        };
    }

    let chain_types: Option<Vec<ChainType>> =
        parse_vector_query!(query.chain_types, "Invalid chain types filter");
    let chain_ids: Option<Vec<i32>> =
        parse_vector_query!(query.chain_ids, "Invalid chain ids filter");
    let protocols: Option<Vec<String>> =
        parse_vector_query!(query.protocols, "Invalid protocols filter");
    let statuses: Option<Vec<CampaignStatus>> =
        parse_vector_query!(query.statuses, "Invalid statuses filter");

    let tvl_range = if let Some(range) = query.tvl_range {
        if range.tvl_from < 0.0 || range.tvl_from >= range.tvl_to || range.tvl_to > MAX_APR {
            api_error!(
                StatusCode::BAD_REQUEST,
                "Invalid TVL range {} to {} provided",
                range.tvl_from,
                range.tvl_to
            );
        }
        Some((range.tvl_from, range.tvl_to))
    } else {
        None
    };

    let PaginatedCampaigns {
        campaigns: raw_campaigns,
        total_items,
    } = unwrap_or_api_error!(
        call_context
            .db
            .get_reward_campaigns(
                query.page - 1,
                query.page_size,
                query.order_by.unwrap_or(RewardCampaignsOrderBy::Apr),
                query.asc.unwrap_or_default(),
                CampaignFilters {
                    chain_types,
                    chain_ids,
                    protocols,
                    statuses,
                    tvl_range,
                },
            )
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read reward campaigns from the database"
    );

    let processed_campaigns = unwrap_or_api_error!(
        process_campaigns(call_context, raw_campaigns).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not process reward campaigns"
    );

    Ok(warp::reply::json(&CampaignsResponse {
        campaigns: processed_campaigns,
        total_items,
    }))
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetPointCampaignsQuery {
    /// The page to fetch (this is not 0 based).
    pub page: i32,
    /// The size of the page to fetch.
    pub page_size: i32,
    /// Optionally sorts the results by this parameter.
    pub order_by: Option<PointCampaignsOrderBy>,
    /// Whether the sorting must be performed in ascending order or not.
    pub asc: Option<bool>,
    /// Optionally filters the campaigns by the chain type where they live in.
    pub chain_types: Option<String>,
    /// Optionally filters the campaigns by the chain where they live in.
    pub chain_ids: Option<String>,
    /// Optionally filters the campaigns by their targeted protocol.
    pub protocols: Option<String>,
    /// Optionally filters the campaigns by their status.
    pub statuses: Option<String>,
    /// Optionally filters the campaigns by their underlying target's TVL.
    #[serde(flatten)]
    pub tvl_range: Option<TvlRangeQuery>,
}

/// Gets point campaigns.
///
/// Gets all the valid paginated point campaigns that have been created in Metrom. Supports optional filtering.
#[utoipa::path(
    get,
    operation_id = "get-point-campaigns-v2",
    path = "/campaigns/points",
    tag = "Campaigns",
    params(GetPointCampaignsQuery),
    responses(
        (status = 200, description = "A list of point campaigns respecting the given filtering rules.", body = CampaignsResponse)
    )
)]
pub async fn get_point_campaigns(
    call_context: Arc<CallContext>,
    query: GetPointCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    if query.page <= 0 {
        api_error!(StatusCode::BAD_REQUEST, "Negative page size given");
    }

    if query.page_size > MAX_PAGE_SIZE {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid page size {} given: can't be more than {}",
            query.page_size,
            MAX_PAGE_SIZE
        );
    };

    macro_rules! parse_vector_query {
        ($query:expr, $error_log:expr) => {
            if let Some(query) = $query {
                Some(
                    unwrap_or_api_error!(
                        decode_vector_query(query),
                        StatusCode::BAD_REQUEST,
                        $error_log
                    )
                    .into_iter()
                    .collect(),
                )
            } else {
                None
            }
        };
    }

    let chain_types: Option<Vec<ChainType>> =
        parse_vector_query!(query.chain_types, "Invalid chain types filter");
    let chain_ids: Option<Vec<i32>> =
        parse_vector_query!(query.chain_ids, "Invalid chain ids filter");
    let protocols: Option<Vec<String>> =
        parse_vector_query!(query.protocols, "Invalid protocols filter");
    let statuses: Option<Vec<CampaignStatus>> =
        parse_vector_query!(query.statuses, "Invalid statuses filter");

    let tvl_range = if let Some(range) = query.tvl_range {
        if range.tvl_from < 0.0 || range.tvl_from >= range.tvl_to || range.tvl_to > MAX_APR {
            api_error!(
                StatusCode::BAD_REQUEST,
                "Invalid TVL range {} to {} provided",
                range.tvl_from,
                range.tvl_to
            );
        }
        Some((range.tvl_from, range.tvl_to))
    } else {
        None
    };

    let PaginatedCampaigns {
        campaigns: raw_campaigns,
        total_items,
    } = unwrap_or_api_error!(
        call_context
            .db
            .get_point_campaigns(
                query.page - 1,
                query.page_size,
                query.order_by.unwrap_or(PointCampaignsOrderBy::DailyPointsPer1k),
                query.asc.unwrap_or_default(),
                CampaignFilters {
                    chain_types,
                    chain_ids,
                    protocols,
                    statuses,
                    tvl_range,
                },
            )
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read point campaigns from the database"
    );

    let processed_campaigns = unwrap_or_api_error!(
        process_campaigns(call_context, raw_campaigns).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not process point campaigns"
    );

    Ok(warp::reply::json(&CampaignsResponse {
        campaigns: processed_campaigns,
        total_items,
    }))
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
    id: B256,
) -> Result<impl Reply, Rejection> {
    let campaign = unwrap_or_api_error!(
        call_context
            .db
            .get_campaign_by_id(chain_type, chain_id, id)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read campaign with id {id} in chain with type {chain_type} and id {chain_id} from the database"
    );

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

pub async fn process_campaigns(
    call_context: Arc<CallContext>,
    campaigns: Vec<Campaign>,
) -> anyhow::Result<Vec<ProcessedCampaign>> {
    #[derive(Default)]
    struct ResolverSelectors {
        tokens: ByChainTypeAndId<HashSet<Address>>,
        amm_pools: ByChainTypeAndId<HashSet<AmmPoolId>>,
    }

    let mut selectors = ResolverSelectors::default();
    for campaign in &campaigns {
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;

        match campaign.distributables {
            Distributables::Rewards(ref rewards) => {
                for reward in &rewards.assets {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(reward.asset);
                }
            }
            Distributables::FixedPoints(_) | Distributables::DynamicPoints(_) => {}
        };

        match campaign.target {
            ExtendedCampaignTarget::Base(ref target) => match target {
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
                CampaignTarget::AaveV3Supply(target)
                | CampaignTarget::AaveV3Borrow(target)
                | CampaignTarget::AaveV3NetSupply(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.collateral);
                }
                CampaignTarget::AaveV3BridgeAndSupply(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.aave_v3_collateral);
                }
                CampaignTarget::HoldFungibleAsset(target) => {
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .insert(target.asset);
                    nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                        .extend(target.staking_assets.iter().copied());
                }
            },
            ExtendedCampaignTarget::AmmPoolNetSwapVolume {
                ref pool_id,
                ref token_address,
            } => {
                nested_entry_or_default!(selectors.amm_pools, chain_type, chain_id).insert(*pool_id);
                nested_entry_or_default!(selectors.tokens, chain_type, chain_id)
                    .insert(*token_address);
            }
        };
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

        let (distributables, snapshotted_at) = process_distributables(&tokens, &campaign)?;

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
            distributables,
            apr: campaign.apr,
            usd_tvl: campaign.usd_tvl,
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
    amm_pools: &ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>>,
) -> anyhow::Result<ProcessedCampaignTarget> {
    let payload = match target {
        ExtendedCampaignTarget::Base(target) => match target {
            CampaignTarget::AmmPoolLiquidity(target)
            | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(target) => {
                let pool = target.pool;
                let base = get_nested!(
                    amm_pools,
                    chain_type,
                    chain_id,
                    pool
                ).with_context(||
                    format!("Could not find resolved AMM pool with id {pool} in chain with type {chain_type} and id {chain_id}"
                ))?.clone();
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
                ProcessedCampaignTargetPayload::AaveV3NetSupply(AaveV3Target {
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
                    boosting_factor: target.boosting_factor.into(),
                }
            }
            CampaignTarget::HoldFungibleAsset(target) => {
                let asset = resolve_token_with_address(tokens, chain_type, chain_id, target.asset)?;
                let mut staking_assets = vec![];
                for asset in target.staking_assets {
                    staking_assets.push(resolve_token_with_address(
                        tokens, chain_type, chain_id, asset,
                    )?);
                }

                ProcessedCampaignTargetPayload::HoldFungibleAsset {
                    asset,
                    staking_assets,
                }
            }
        },
        ExtendedCampaignTarget::AmmPoolNetSwapVolume {
            pool_id,
            token_address,
        } => {
            ProcessedCampaignTargetPayload::AmmPoolNetSwapVolume {
                amm_pool: AmmPoolWithId { 
                    id: pool_id,
                    base: get_nested!(
                        amm_pools,
                        chain_type,
                        chain_id,
                        pool_id
                    ).with_context(||
                        format!("Could not find resolved AMM pool with id {pool_id} in chain with type {chain_type} and id {chain_id}"
                    ))?.clone()
                },
                target_token: resolve_token_with_address(tokens, chain_type, chain_id, token_address)?,
            }
        }
    };

    Ok(ProcessedCampaignTarget {
        chain_type,
        chain_id,
        payload,
    })
}

fn process_distributables(
    tokens: &ByChainTypeAndId<HashMap<Address, Token>>,
    campaign: &Campaign,
) -> anyhow::Result<(ProcessedCampaignDistributables, Option<NaiveDateTime>)> {
    let full_duration = (campaign.to - campaign.from).num_seconds();
    let full_duration: U256 = full_duration
        .try_into()
        .context("Could not convert full duration")?;
    let now = Utc::now().timestamp();
    let campaign_from_unix = campaign.from.and_utc().timestamp();
    let campaign_to_unix = campaign.to.and_utc().timestamp();
    let remaining_duration: U256 = if now < campaign_from_unix {
        campaign_to_unix - campaign_from_unix
    } else if campaign_from_unix <= now && now < campaign_to_unix {
        campaign_to_unix - now
    } else {
        0
    }
    .try_into()
    .context("Could not convert remaining duration")?;

    Ok(match campaign.distributables {
        Distributables::Rewards(ref rewards) => {
            let mut assets = vec![];
            for reward in &rewards.assets {
                assets.push(ProcessedReward {
                    asset: resolve_token_with_address(
                        tokens,
                        campaign.chain_type,
                        campaign.chain_id,
                        reward.asset,
                    )?,
                    amount: reward.amount.into(),
                    usd_price: reward.usd_price,
                    remaining: (reward.amount * remaining_duration / full_duration).into(),
                });
            }

            (
                ProcessedCampaignDistributables::Rewards(ProcessedRewards {
                    daily_usd: rewards.daily_usd,
                    assets,
                }),
                campaign.snapshotted_at,
            )
        }
        Distributables::FixedPoints(ref points) => (
            ProcessedCampaignDistributables::FixedPoints(ProcessedFixedPoints {
                daily_per_1k: points.daily_per_1k,
                amount: points.amount.into(),
            }),
            campaign.updated_at,
        ),
        Distributables::DynamicPoints(ref points) => (
            ProcessedCampaignDistributables::DynamicPoints(ProcessedDynamicPoints {
                daily_per_1k: points.daily_per_1k,
                distribution_interval_seconds: points.distribution_interval_seconds,
                multiplier: points.multiplier,
            }),
            campaign.updated_at,
        ),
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
