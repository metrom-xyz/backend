use std::{collections::HashSet, sync::Arc};

use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use chrono::Utc;
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::{
    constants::MAX_APR,
    http::ApiError,
    types::{address::Address, chain_scoped_b256::ChainScopedB256, chain_type::ChainType},
    utils::decode_vector_query,
};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::join;
use utoipa::{IntoParams, ToSchema};

use crate::{
    clients::{afx::AfxApiClient, turtle::TurtleApiClient, yield_seeker::YieldSeekerApiClient},
    db::{
        Db,
        campaigns::{
            BaseCampaignsOrderBy, Campaign, CampaignFilters, CampaignStatus, Distributables,
            PaginatedData, RewardCampaignsOrderBy,
        },
    },
    routes::v2::campaigns::{
        CampaignsResponse, MAX_PAGE_SIZE, ProcessedItemCampaign, TvlRangeQuery,
        process_campaign_items, process_campaigns,
    },
    types::call_context::CallContext,
};

macro_rules! parse_vector_query {
    ($ty:ty, $query:expr, $error_log:expr) => {
        if let Some(query) = $query {
            Some(
                decode_vector_query::<$ty>(query)
                    .map_err(|cause| ApiError {
                        status: StatusCode::BAD_REQUEST,
                        message: $error_log.into(),
                        cause: Some(cause.into()),
                    })?
                    .into_iter()
                    .collect(),
            )
        } else {
            None
        }
    };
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
    /// Optionally filters the campaigns by their status.
    pub statuses: Option<String>,
    /// Optionally filters the campaigns by the chain type where they live in.
    pub chain_types: Option<String>,
    /// Optionally filters the campaigns by the chain where they live in.
    pub chain_ids: Option<String>,
    /// Optionally filters the campaigns by their targeted protocol.
    pub protocols: Option<String>,
    /// Optionally filters the campaigns by their underlying target's TVL.
    #[serde(flatten)]
    pub tvl_range: Option<TvlRangeQuery>,
    /// Optionally filters the campaigns by their owners.
    pub owners: Option<String>,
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
    State(call_context): State<Arc<CallContext>>,
    AxumQuery(query): AxumQuery<GetRewardCampaignsQuery>,
) -> Result<Json<CampaignsResponse>, ApiError> {
    if query.page <= 0 {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "Negative page size given".into(),
            cause: None,
        });
    }
    let page_index = query.page - 1;

    if query.page_size > MAX_PAGE_SIZE {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid page size {} given: can't be more than {}",
                query.page_size, MAX_PAGE_SIZE
            ),
            cause: None,
        });
    };

    let order_by = query
        .order_by
        .unwrap_or(RewardCampaignsOrderBy::DailyUsdRewards);

    let chain_types: Option<Vec<ChainType>> =
        parse_vector_query!(ChainType, query.chain_types, "Invalid chain types filter");
    let chain_ids: Option<Vec<i32>> =
        parse_vector_query!(i32, query.chain_ids, "Invalid chain ids filter");

    let owners: Option<Vec<Address>> =
        parse_vector_query!(Address, query.owners, "Invalid owners filter");
    let campaign_ids = if let Some(owners) = owners {
        let owners: HashSet<Address> = owners.into_iter().collect();
        let mut futures = FuturesUnordered::<_>::new();
        for (context_chain_type, chains) in call_context.chain_context.iter() {
            if chain_types
                .as_ref()
                .is_some_and(|types| !types.contains(context_chain_type))
            {
                continue;
            }
            for chain_id in chains.keys() {
                if chain_ids
                    .as_ref()
                    .is_some_and(|ids| !ids.contains(chain_id))
                {
                    continue;
                }
                let context_chain_type = *context_chain_type;
                let chain_id = *chain_id;
                let resolver = call_context.resolver.clone();
                let owners = owners.clone();
                futures.push(async move {
                    resolver
                        .resolve_campaign_ids_by_owners_in_chain(context_chain_type, chain_id, owners)
                        .await
                        .map(|entries| entries.into_values().flatten().collect::<Vec<_>>())
                        .map_err(move |err| {
                            anyhow::anyhow!(
                                "Could not resolve campaign ids by owners in chain with type {context_chain_type} and id {chain_id}: {err:?}"
                            )
                        })
                });
            }
        }

        let mut campaign_ids = vec![];
        while let Some(result) = futures.next().await {
            match result {
                Ok(res) => {
                    campaign_ids.extend(res);
                }
                Err(err) => {
                    tracing::warn!("Could not fetch campaign ids owned by owners: {err:?}")
                }
            }
        }

        Some(campaign_ids)
    } else {
        None
    };

    let protocols: Option<Vec<String>> =
        parse_vector_query!(String, query.protocols, "Invalid protocols filter");
    let statuses: Option<Vec<CampaignStatus>> =
        parse_vector_query!(CampaignStatus, query.statuses, "Invalid statuses filter");

    let tvl_range = if let Some(range) = query.tvl_range {
        if range.tvl_from < 0.0 || range.tvl_from >= range.tvl_to || range.tvl_to > MAX_APR {
            return Err(ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "Invalid TVL range {} to {} provided",
                    range.tvl_from, range.tvl_to
                ),
                cause: None,
            });
        }
        Some((range.tvl_from, range.tvl_to))
    } else {
        None
    };

    let configured_chain_ids: Vec<i32> = call_context
        .chain_context
        .iter()
        .filter(|(chain_type, _)| {
            chain_types
                .as_ref()
                .is_none_or(|chain_types| chain_types.contains(chain_type))
        })
        .flat_map(|(_, chains)| chains.keys().copied())
        .collect();
    let chain_ids = match chain_ids.clone() {
        Some(requested) => Some(
            requested
                .into_iter()
                .filter(|chain_id| configured_chain_ids.contains(chain_id))
                .collect(),
        ),
        None => Some(configured_chain_ids),
    };

    let filters = CampaignFilters {
        ids: campaign_ids.clone(),
        chain_types: chain_types.clone(),
        chain_ids,
        protocols: protocols.clone(),
        statuses: statuses.clone(),
        tvl_range,
    };

    let (campaigns_from_db, turtle_opportunities, afx_opportunities, yield_seeker_opportunities) = join!(
        fetch_campaigns_from_db(
            call_context.db.clone(),
            page_index,
            query.page_size,
            order_by,
            query.asc.unwrap_or_default(),
            &filters
        ),
        fetch_turtle_opportunities(call_context.turtle.clone(), &filters),
        fetch_afx_opportunities(call_context.afx.clone(), &filters),
        fetch_yield_seeker_opportunities(call_context.yield_seeker.clone(), &filters)
    );

    let mut campaigns = vec![campaigns_from_db.map_err(|cause| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: "Could not read campaigns from the database".into(),
        cause: Some(cause),
    })?];
    if let Some(turtle) = turtle_opportunities {
        campaigns.push(turtle);
    }
    if let Some(afx) = afx_opportunities {
        campaigns.push(afx);
    }
    if let Some(yield_seeker) = yield_seeker_opportunities {
        campaigns.push(yield_seeker);
    }

    let paginated_campaigns = merge_reward_campaigns(
        campaigns,
        page_index,
        query.page_size,
        order_by,
        query.asc.unwrap_or_default(),
    );

    let processed_campaigns = process_campaigns(call_context, paginated_campaigns.campaigns)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not process reward campaigns".into(),
            cause: Some(cause),
        })?;

    Ok(Json(CampaignsResponse {
        campaigns: processed_campaigns,
        total_items: paginated_campaigns.total_items,
    }))
}

async fn fetch_campaigns_from_db(
    db: Arc<Db>,
    page_index: i32,
    page_size: i32,
    order_by: RewardCampaignsOrderBy,
    asc: bool,
    filters: &CampaignFilters,
) -> anyhow::Result<PaginatedData<Campaign>> {
    db.get_reward_campaigns(page_index, page_size, order_by, asc, filters)
        .await
}

async fn fetch_turtle_opportunities(
    turtle: Option<Arc<TurtleApiClient>>,
    filters: &CampaignFilters,
) -> Option<PaginatedData<Campaign>> {
    if filters.ids.is_none()
        && filters
            .protocols
            .as_ref()
            .is_none_or(|protocols| protocols.contains(&"turtle".into()))
        && let Some(turtle) = turtle
    {
        match turtle
            .fetch_opportunities_as_campaigns(
                filters.chain_types.clone(),
                filters.chain_ids.clone(),
                filters.statuses.clone(),
                filters.tvl_range,
            )
            .await
        {
            Ok(campaigns) => Some(campaigns),
            Err(err) => {
                tracing::warn!("Could not fetch Turtle campaigns, ignoring them: {err:?}");
                None
            }
        }
    } else {
        None
    }
}

async fn fetch_afx_opportunities(
    afx: Option<Arc<AfxApiClient>>,
    filters: &CampaignFilters,
) -> Option<PaginatedData<Campaign>> {
    if filters.ids.is_none()
        && filters
            .protocols
            .as_ref()
            .is_none_or(|protocols| protocols.contains(&"afx".into()))
        && let Some(afx) = afx
    {
        match afx
            .fetch_vaults_as_campaigns(
                filters.chain_types.clone(),
                filters.chain_ids.clone(),
                filters.statuses.clone(),
                filters.tvl_range,
            )
            .await
        {
            Ok(campaigns) => Some(campaigns),
            Err(err) => {
                tracing::warn!("Could not fetch AFX campaigns, ignoring them: {err:?}");
                None
            }
        }
    } else {
        None
    }
}

async fn fetch_yield_seeker_opportunities(
    yield_seeker: Option<Arc<YieldSeekerApiClient>>,
    filters: &CampaignFilters,
) -> Option<PaginatedData<Campaign>> {
    if filters.ids.is_none()
        && filters
            .protocols
            .as_ref()
            .is_none_or(|protocols| protocols.contains(&"yield-seeker".into()))
        && let Some(ref yield_seeker) = yield_seeker
    {
        match yield_seeker
            .fetch_campaigns(
                filters.chain_types.clone(),
                filters.chain_ids.clone(),
                filters.statuses.clone(),
                filters.tvl_range,
            )
            .await
        {
            Ok(campaigns) => Some(campaigns),
            Err(err) => {
                tracing::warn!("Could not fetch YieldSeeker campaigns, ignoring them: {err:?}");
                None
            }
        }
    } else {
        None
    }
}

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct GetRewardCampaignItemsQuery {
    /// The page to fetch (this is not 0 based).
    pub page: i32,
    /// The size of the page to fetch.
    pub page_size: i32,
    /// Optionally sorts the results by this parameter.
    pub order_by: Option<RewardCampaignsOrderBy>,
    /// Whether the sorting must be performed in ascending order or not.
    pub asc: Option<bool>,
    /// Optionally filters the campaigns by their status.
    pub statuses: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CampaignItemsResponse {
    /// The campaigns
    pub campaigns: Vec<ProcessedItemCampaign>,
    /// The total amount of items
    pub total_items: i64,
}

/// Gets reward campaign items.
///
/// Gets all the valid paginated reward campaign items for a certain campaigns aggregate. Supports optional filtering.
#[utoipa::path(
    get,
    operation_id = "get-reward-campaign-items-v2",
    path = "/campaigns/rewards/{chainType}/{chainId}/{id}/items",
    tag = "Campaigns",
    params(
        ("chainType" = ChainType, Path, description = "The type of the chain where the items live on."),
        ("chainId" = i32, Path, description = "The id of the chain where the items live on."),
        ("id" = String, Path, description = "The id of one of the campaigns in the aggregate."),
        GetRewardCampaignItemsQuery
    ),
    responses(
        (status = 200, description = "A list of reward campaign items respecting the given filtering rules.", body = CampaignsResponse)
    )
)]
pub async fn get_reward_campaign_items(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, id)): Path<(ChainType, i32, String)>,
    AxumQuery(query): AxumQuery<GetRewardCampaignItemsQuery>,
) -> Result<Json<CampaignItemsResponse>, ApiError> {
    let id = ChainScopedB256::decode(chain_type, &id).map_err(|cause| ApiError {
        status: StatusCode::BAD_REQUEST,
        message: format!("Invalid campaign id {id} for chain type {chain_type}"),
        cause: Some(cause.into()),
    })?;

    if query.page <= 0 {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: "Negative page size given".into(),
            cause: None,
        });
    }
    let page_index = query.page - 1;

    if query.page_size > MAX_PAGE_SIZE {
        return Err(ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!(
                "Invalid page size {} given: can't be more than {}",
                query.page_size, MAX_PAGE_SIZE
            ),
            cause: None,
        });
    };

    let statuses: Option<Vec<CampaignStatus>> =
        parse_vector_query!(CampaignStatus, query.statuses, "Invalid statuses filter");

    let campaigns = call_context
        .db
        .get_reward_campaign_items(
            chain_type,
            chain_id,
            id,
            page_index,
            query.page_size,
            query
                .order_by
                .unwrap_or(RewardCampaignsOrderBy::DailyUsdRewards),
            query.asc.unwrap_or_default(),
            statuses,
        )
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not read reward campaign items from the database".into(),
            cause: Some(cause),
        })?;

    let paginated_campaigns = PaginatedData {
        total_items: campaigns.total_items,
        campaigns: campaigns
            .campaigns
            .into_iter()
            .skip((page_index * query.page_size) as usize)
            .take(query.page_size as usize)
            .collect(),
    };

    let processed_campaign_items = process_campaign_items(
        chain_type,
        chain_id,
        call_context,
        paginated_campaigns.campaigns,
    )
    .await
    .map_err(|cause| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: "Could not process reward campaign items".into(),
        cause: Some(cause),
    })?;

    Ok(Json(CampaignItemsResponse {
        campaigns: processed_campaign_items,
        total_items: paginated_campaigns.total_items,
    }))
}

fn merge_reward_campaigns(
    paginated_campaigns: Vec<PaginatedData<Campaign>>,
    page_index: i32,
    page_size: i32,
    order_by: RewardCampaignsOrderBy,
    order_direction_asc: bool,
) -> PaginatedData<Campaign> {
    let now = Utc::now().naive_utc();

    let mut active = vec![];
    let mut upcoming = vec![];
    let mut ended = vec![];
    let mut total_items = 0;
    for page in paginated_campaigns {
        for campaign in page.campaigns {
            if campaign.from <= now && campaign.to >= now {
                active.push(campaign);
            } else if campaign.from > now {
                upcoming.push(campaign);
            } else {
                ended.push(campaign)
            }
        }
        total_items += page.total_items;
    }

    active.sort_by(|x, y| {
        use std::cmp::Ordering::*;

        let sorting = match order_by {
            RewardCampaignsOrderBy::Base(order_by) => match order_by {
                BaseCampaignsOrderBy::From => x.from.cmp(&y.from),
                BaseCampaignsOrderBy::UsdTvl => x.usd_tvl.partial_cmp(&y.usd_tvl).unwrap_or(Equal),
            },
            RewardCampaignsOrderBy::DailyUsdRewards => {
                let x_daily_usd_per_1k = match x.distributables {
                    Some(Distributables::Rewards(ref rewards)) => rewards.daily_usd,
                    Some(Distributables::FixedPoints(_))
                    | Some(Distributables::DynamicPoints(_))
                    | None => None,
                };

                let y_daily_usd_per_1k = match y.distributables {
                    Some(Distributables::Rewards(ref rewards)) => rewards.daily_usd,
                    Some(Distributables::FixedPoints(_))
                    | Some(Distributables::DynamicPoints(_))
                    | None => None,
                };

                x_daily_usd_per_1k
                    .partial_cmp(&y_daily_usd_per_1k)
                    .unwrap_or(Equal)
            }
            RewardCampaignsOrderBy::Apr => x.apr.partial_cmp(&y.apr).unwrap_or(Equal),
        };

        if order_direction_asc {
            sorting
        } else {
            sorting.reverse()
        }
    });

    upcoming.sort_by_key(|c| c.from);
    ended.sort_by_key(|y| std::cmp::Reverse(y.to));

    let mut campaigns = Vec::with_capacity(active.len() + upcoming.len() + ended.len());
    campaigns.extend(active);
    campaigns.extend(upcoming);
    campaigns.extend(ended);

    PaginatedData {
        total_items,
        campaigns: campaigns
            .into_iter()
            .skip((page_index * page_size) as usize)
            .take(page_size as usize)
            .collect(),
    }
}
