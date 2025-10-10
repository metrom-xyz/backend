mod activities;
mod amm_pools;
mod campaigns;
mod claims;
mod data_hashes;
mod fee_tokens;
mod fungible_assets;
mod gmx_v1;
mod kpi_measurements;
mod leaderboards;
mod liquity_v2;
mod reward_tokens;
mod ticks;

use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::{
    types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType},
    warp::trace_route_success,
};
use utoipa::OpenApi;
use warp::{Filter, filters::BoxedFilter};

use crate::{routes, types::CallContext};

#[derive(OpenApi)]
#[openapi(paths(
    amm_pools::get_amm_pools,
    amm_pools::get_amm_pool,
    amm_pools::get_amm_pool_liquidities_by_addresses,
    campaigns::get_campaigns,
    campaigns::get_campaign,
    reward_tokens::get_reward_tokens,
    fee_tokens::get_fee_tokens,
    activities::get_activities,
    claims::get_claims,
    claims::get_reimbursements,
    kpi_measurements::get_kpi_measurements,
    leaderboards::get_leaderboards,
    ticks::get_initialized_ticks,
    ticks::get_liquidity_in_range,
    liquity_v2::get_collaterals,
    data_hashes::get_data_hashes,
    gmx_v1::get_collaterals,
    fungible_assets::get_fungible_asset_data,
))]
pub struct ApiDoc;

pub fn get_routes(
    global_filter: BoxedFilter<(Arc<CallContext>,)>,
) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
    let v1_filter = global_filter.and(warp::get()).and(warp::path("v1"));

    let get_amm_pools = v1_filter
        .clone()
        .and(warp::path!("amm-pools" / i32 / String))
        .and_then(|call_context, chain_id, dex_slug: String| async move {
            if dex_slug.parse::<Address>().is_err() {
                #[allow(deprecated)]
                amm_pools::get_amm_pools(call_context, chain_id, dex_slug).await
            } else {
                Err(warp::reject())
            }
        })
        .with(trace_route_success("/v1/amm-pools/$chainId/$dex"));

    let get_amm_pool = v1_filter
        .clone()
        .and(warp::path!("amm-pools" / i32 / AmmPoolId))
        .and_then(
            #[allow(deprecated)]
            amm_pools::get_amm_pool,
        )
        .with(trace_route_success("/v1/amm-pools/$chainId/$id"));

    let get_amm_pool_liquidities_by_addresses = v1_filter
        .clone()
        .and(warp::path!(
            "amm-pools" / i32 / AmmPoolId / "liquidities-by-addresses"
        ))
        .and(warp::query::<
            routes::v2::amm_pools::GetPoolLiquiditiesByAddressesQuery,
        >())
        .and_then(
            #[allow(deprecated)]
            amm_pools::get_amm_pool_liquidities_by_addresses,
        )
        .with(trace_route_success(
            "/v1/amm-pools/$chainId/$id/liquidities-by-addresses",
        ));

    let get_campaigns = v1_filter
        .clone()
        .and(warp::path!("campaigns"))
        .and(warp::query::<campaigns::GetCampaignsQuery>())
        .and_then(
            #[allow(deprecated)]
            campaigns::get_campaigns,
        )
        .with(trace_route_success("/v1/campaigns"));

    let get_campaign = v1_filter
        .clone()
        .and(warp::path!("campaigns" / i32 / B256))
        .and_then(
            #[allow(deprecated)]
            campaigns::get_campaign,
        )
        .with(trace_route_success("/v1/campaigns/$chainId/$id"));

    let get_reward_tokens = v1_filter
        .clone()
        .and(warp::path!("reward-tokens" / i32))
        .and_then(
            #[allow(deprecated)]
            reward_tokens::get_reward_tokens,
        )
        .with(trace_route_success("/v1/reward-tokens/$chainId"));

    let get_fee_tokens = v1_filter
        .clone()
        .and(warp::path!("fee-tokens" / i32))
        .and_then(
            #[allow(deprecated)]
            fee_tokens::get_fee_tokens,
        )
        .with(trace_route_success("/v1/fee-tokens/$chainId"));

    let get_activities = v1_filter
        .clone()
        .and(warp::path!("activities" / i32 / Address))
        .and(warp::query::<routes::v2::activities::Query>())
        .and_then(
            #[allow(deprecated)]
            activities::get_activities,
        )
        .with(trace_route_success("/v1/activities/chainId/$user"));

    let get_claims = v1_filter
        .clone()
        .and(warp::path!("claims" / Address))
        .and(warp::query::<claims::GetClaimsQuery>())
        .and_then(
            #[allow(deprecated)]
            claims::get_claims,
        )
        .with(trace_route_success("/v1/claims/$user"));

    let get_claim_accounts = v1_filter
        .clone()
        .and(warp::path!("claims" / "accounts"))
        .and_then(
            #[allow(deprecated)]
            claims::get_claim_accounts,
        )
        .with(trace_route_success("/v1/claims/accounts"));

    let get_reimbursements = v1_filter
        .clone()
        .and(warp::path!("reimbursements" / Address))
        .and_then(
            #[allow(deprecated)]
            claims::get_reimbursements,
        )
        .with(trace_route_success("/v1/reimbursements/$user"));

    let get_kpi_measurements = v1_filter
        .clone()
        .and(warp::path!("kpi-measurements" / i32 / B256))
        .and(warp::query::<routes::v2::kpi_measurements::Query>())
        .and_then(
            #[allow(deprecated)]
            kpi_measurements::get_kpi_measurements,
        )
        .with(trace_route_success(
            "/v1/kpi-measurements/$chainId/$campaignId",
        ));

    let get_leaderboards = v1_filter
        .clone()
        .and(warp::path!("leaderboards" / i32 / B256))
        .and(warp::query::<routes::v2::leaderboards::Query>())
        .and_then(
            #[allow(deprecated)]
            leaderboards::get_leaderboards,
        )
        .with(trace_route_success("/v1/leaderboards/$chainId/$campaignId"));

    let get_initialized_ticks = v1_filter
        .clone()
        .and(warp::path!("initialized-ticks" / i32 / AmmPoolId))
        .and(warp::query::<routes::v2::ticks::InitializedTicksQuery>())
        .and_then(
            #[allow(deprecated)]
            ticks::get_initialized_ticks,
        )
        .with(trace_route_success(
            "/v1/initialized-ticks/$chainId/$poolId",
        ));

    let get_liquidity_in_range = v1_filter
        .clone()
        .and(warp::path!("liquidities-in-range" / i32 / AmmPoolId))
        .and(warp::query::<routes::v2::ticks::LiquidityInRangeQuery>())
        .and_then(
            #[allow(deprecated)]
            ticks::get_liquidity_in_range,
        )
        .with(trace_route_success(
            "/v1/liquidities-in-range/$chainId/$poolId",
        ));

    let get_liquity_v2_collaterals = v1_filter
        .clone()
        .and(warp::path!("liquity-v2" / i32 / String / "collaterals"))
        .and_then(
            #[allow(deprecated)]
            liquity_v2::get_collaterals,
        )
        .with(trace_route_success(
            "/v1/liquity-v2/$chainId/$brand/collaterals",
        ));

    let get_data_hashes = v1_filter
        .clone()
        .and(warp::path!("data-hashes" / i32 / B256))
        .and(warp::query::<routes::v2::data_hashes::Query>())
        .and_then(
            #[allow(deprecated)]
            data_hashes::get_data_hashes,
        )
        .with(trace_route_success("/v1/data-hashes/$chainId/$campaignId"));

    let get_gmx_v1_collaterals = v1_filter
        .clone()
        .and(warp::path!("gmx-v1" / i32 / String / "collaterals"))
        .and_then(
            #[allow(deprecated)]
            gmx_v1::get_collaterals,
        )
        .with(trace_route_success(
            "/v1/gmx-v1/$chainId/$brand/collaterals",
        ));

    let get_fungible_asset_data = v1_filter
        .clone()
        .and(warp::path!("fungible-assets" / ChainType / i32 / Address))
        .and_then(fungible_assets::get_fungible_asset_data)
        .with(trace_route_success(
            "/v1/fungible-assets/$chainType/$chainId/$address",
        ));

    get_campaigns
        .or(get_campaign)
        .or(get_amm_pools)
        .or(get_amm_pool)
        .or(get_amm_pool_liquidities_by_addresses)
        .or(get_reward_tokens)
        .or(get_fee_tokens)
        .or(get_activities)
        .or(get_claims)
        .or(get_claim_accounts)
        .or(get_reimbursements)
        .or(get_kpi_measurements)
        .or(get_leaderboards)
        .or(get_initialized_ticks)
        .or(get_liquidity_in_range)
        .or(get_liquity_v2_collaterals)
        .or(get_data_hashes)
        .or(get_gmx_v1_collaterals)
        .or(get_fungible_asset_data)
}
