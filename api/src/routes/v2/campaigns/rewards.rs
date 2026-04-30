use std::sync::Arc;

use alloy::primitives::B256;
use chrono::Utc;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    api_error,
    constants::MAX_APR,
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
    utils::decode_vector_query,
    warp::json_reply,
};
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::join;
use utoipa::{IntoParams, ToSchema};
use warp::{reject::Rejection, reply::Reply};

use crate::{
    clients::{turtle::TurtleApiClient, yield_seeker::YieldSeekerApiClient},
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
    call_context: Arc<CallContext>,
    query: GetRewardCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    if query.page <= 0 {
        api_error!(StatusCode::BAD_REQUEST, "Negative page size given");
    }
    let page_index = query.page - 1;

    if query.page_size > MAX_PAGE_SIZE {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid page size {} given: can't be more than {}",
            query.page_size,
            MAX_PAGE_SIZE
        );
    };

    let order_by = query
        .order_by
        .unwrap_or(RewardCampaignsOrderBy::DailyUsdRewards);

    let owners: Option<Vec<Address>> = parse_vector_query!(query.owners, "Invalid owners filter");
    let campaign_ids = if let Some(owners) = owners {
        let mut futures = FuturesUnordered::<_>::new();
        for (context_chain_type, chains) in call_context.chain_context.iter() {
            for (chain_id, chain_context) in chains.iter() {
                futures.push(
                unwrap_or_api_error!(
                    chain_context
                        .data_sources
                        .try_get_metrom(*context_chain_type, *chain_id),
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "No Metrom data source"
                )
                .fetch_campaign_ids_by_owners(owners.clone())
                .map_err(move |err| anyhow::anyhow!(
                    "Could not fetch campaign ids by owners in chain with type {context_chain_type} and id {chain_id}: {err:?}"
                )),
            );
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

    let filters = CampaignFilters {
        ids: campaign_ids.clone(),
        chain_types: chain_types.clone(),
        chain_ids: chain_ids.clone(),
        protocols: protocols.clone(),
        statuses: statuses.clone(),
        tvl_range,
    };

    let (campaigns_from_db, turtle_opportunities, yield_seeker_opportunities) = join!(
        fetch_campaigns_from_db(
            call_context.db.clone(),
            page_index,
            query.page_size,
            order_by,
            query.asc.unwrap_or_default(),
            &filters
        ),
        fetch_turtle_opportunities(call_context.turtle.clone(), &filters),
        fetch_yield_seeker_opportunities(call_context.yield_seeker.clone(), &filters)
    );

    let mut campaigns = vec![unwrap_or_api_error!(
        campaigns_from_db,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read reward campaigns from the database"
    )];
    if let Some(turtle) = turtle_opportunities {
        campaigns.push(turtle);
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

    let processed_campaigns = unwrap_or_api_error!(
        process_campaigns(call_context, paginated_campaigns.campaigns).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not process reward campaigns"
    );

    Ok(json_reply(&CampaignsResponse {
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
    call_context: Arc<CallContext>,
    query: GetRewardCampaignItemsQuery,
    chain_type: ChainType,
    chain_id: i32,
    id: B256,
) -> Result<impl Reply, Rejection> {
    if query.page <= 0 {
        api_error!(StatusCode::BAD_REQUEST, "Negative page size given");
    }
    let page_index = query.page - 1;

    if query.page_size > MAX_PAGE_SIZE {
        api_error!(
            StatusCode::BAD_REQUEST,
            "Invalid page size {} given: can't be more than {}",
            query.page_size,
            MAX_PAGE_SIZE
        );
    };

    let statuses: Option<Vec<CampaignStatus>> =
        parse_vector_query!(query.statuses, "Invalid statuses filter");

    let campaigns = unwrap_or_api_error!(
        call_context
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
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read reward campaign items from the database"
    );

    let paginated_campaigns = PaginatedData {
        total_items: campaigns.total_items,
        campaigns: campaigns
            .campaigns
            .into_iter()
            .skip((page_index * query.page_size) as usize)
            .take(query.page_size as usize)
            .collect(),
    };

    let processed_campaign_items = unwrap_or_api_error!(
        process_campaign_items(
            chain_type,
            chain_id,
            call_context,
            paginated_campaigns.campaigns
        )
        .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not process reward campaign items"
    );

    Ok(json_reply(&CampaignItemsResponse {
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
    ended.sort_by(|x, y| y.to.cmp(&x.to));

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
