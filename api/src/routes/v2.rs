pub mod aave_v3;
pub mod activities;
pub mod amm_pools;
pub mod campaigns;
pub mod claims;
pub mod data_hashes;
pub mod fee_tokens;
pub mod fungible_assets;
pub mod gmx_v1;
pub mod kpi_measurements;
pub mod leaderboards;
pub mod liquity_v2;
pub mod reward_tokens;
pub mod ticks;

use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::{
    types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType},
    warp::trace_route_success,
};
use utoipa::OpenApi;
use warp::{Filter, filters::BoxedFilter};

use crate::types::call_context::CallContext;

#[derive(OpenApi)]
#[openapi(paths(
    campaigns::get_reward_campaigns,
    campaigns::get_point_campaigns,
    campaigns::get_campaign,
    amm_pools::get_amm_pools,
    amm_pools::get_amm_pool,
    amm_pools::get_amm_pool_liquidities_by_addresses,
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
    aave_v3::get_collaterals,
    fungible_assets::get_fungible_asset_data,
))]
pub struct ApiDoc;

pub fn get_routes(
    global_filter: BoxedFilter<(Arc<CallContext>,)>,
) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
    let v2_filter = global_filter.and(warp::get()).and(warp::path("v2"));

    let get_reward_campaigns = v2_filter
        .clone()
        .and(warp::query::<campaigns::GetRewardCampaignsQuery>())
        .and(warp::path!("campaigns" / "rewards"))
        .and_then(campaigns::get_reward_campaigns)
        .with(trace_route_success("/v2/campaigns/rewards"));

    let get_point_campaigns = v2_filter
        .clone()
        .and(warp::query::<campaigns::GetPointCampaignsQuery>())
        .and(warp::path!("campaigns" / "points"))
        .and_then(campaigns::get_point_campaigns)
        .with(trace_route_success("/v2/campaigns/points"));

    let get_campaign = v2_filter
        .clone()
        .and(warp::path!("campaigns" / ChainType / i32 / B256))
        .and_then(campaigns::get_campaign)
        .with(trace_route_success(
            "/v2/campaigns/$chainType/$chainId/$campaignId",
        ));

    let get_amm_pools = v2_filter
        .clone()
        .and(warp::path!("amm-pools" / ChainType / i32 / String))
        .and_then(
            |call_context, chain_type, chain_id, dex_slug: String| async move {
                if dex_slug.parse::<Address>().is_err() {
                    amm_pools::get_amm_pools(call_context, chain_type, chain_id, dex_slug).await
                } else {
                    Err(warp::reject())
                }
            },
        )
        .with(trace_route_success(
            "/v2/amm-pools/$chainType/$chainId/$dex",
        ));

    let get_amm_pool = v2_filter
        .clone()
        .and(warp::path!("amm-pools" / ChainType / i32 / AmmPoolId))
        .and_then(amm_pools::get_amm_pool)
        .with(trace_route_success("/v2/amm-pools/$chainType/$chainId/$id"));

    let get_amm_pool_liquidities_by_addresses = v2_filter
        .clone()
        .and(warp::path!(
            "amm-pools" / ChainType / i32 / AmmPoolId / "liquidities-by-addresses"
        ))
        .and(warp::query::<amm_pools::GetPoolLiquiditiesByAddressesQuery>())
        .and_then(amm_pools::get_amm_pool_liquidities_by_addresses)
        .with(trace_route_success(
            "/v2/amm-pools/$chainType/$chainId/$id/liquidities-by-addresses",
        ));

    let get_reward_tokens = v2_filter
        .clone()
        .and(warp::path!("reward-tokens" / ChainType / i32))
        .and_then(reward_tokens::get_reward_tokens)
        .with(trace_route_success("/v2/reward-tokens/$chainId"));

    let get_fee_tokens = v2_filter
        .clone()
        .and(warp::path!("fee-tokens" / ChainType / i32))
        .and_then(fee_tokens::get_fee_tokens)
        .with(trace_route_success("/v2/fee-tokens/$chainId"));

    let get_activities = v2_filter
        .clone()
        .and(warp::path!("activities" / ChainType / i32 / Address))
        .and(warp::query::<activities::Query>())
        .and_then(activities::get_activities)
        .with(trace_route_success(
            "/v2/activities/$chainType/$chainId/$user",
        ));

    let get_claims = v2_filter
        .clone()
        .and(warp::path!("claims" / Address))
        .and(warp::query::<claims::GetClaimsQuery>())
        .and_then(claims::get_claims)
        .with(trace_route_success("/v2/claims/$user"));

    let get_claim_accounts = v2_filter
        .clone()
        .and(warp::path!("claims" / "accounts"))
        .and_then(claims::get_claim_accounts)
        .with(trace_route_success("/v2/claims/accounts"));

    let get_reimbursements = v2_filter
        .clone()
        .and(warp::path!("reimbursements" / Address))
        .and_then(claims::get_reimbursements)
        .with(trace_route_success("/v2/reimbursements/$user"));

    let get_kpi_measurements = v2_filter
        .clone()
        .and(warp::path!("kpi-measurements" / ChainType / i32 / B256))
        .and(warp::query::<kpi_measurements::Query>())
        .and_then(kpi_measurements::get_kpi_measurements)
        .with(trace_route_success(
            "/v2/kpi-measurements/$chainType/$chainId/$campaignId",
        ));

    let get_leaderboards = v2_filter
        .clone()
        .and(warp::path!("leaderboards" / ChainType / i32 / B256))
        .and(warp::query::<leaderboards::Query>())
        .and_then(leaderboards::get_leaderboards)
        .with(trace_route_success(
            "/v2/leaderboards/$chainType/$chainId/$campaignId",
        ));

    let get_initialized_ticks = v2_filter
        .clone()
        .and(warp::path!(
            "initialized-ticks" / ChainType / i32 / AmmPoolId
        ))
        .and(warp::query::<ticks::InitializedTicksQuery>())
        .and_then(ticks::get_initialized_ticks)
        .with(trace_route_success(
            "/v2/initialized-ticks/$chainType/$chainId/$poolId",
        ));

    let get_liquidity_in_range = v2_filter
        .clone()
        .and(warp::path!(
            "liquidities-in-range" / ChainType / i32 / AmmPoolId
        ))
        .and(warp::query::<ticks::LiquidityInRangeQuery>())
        .and_then(ticks::get_liquidity_in_range)
        .with(trace_route_success(
            "/v2/liquidities-in-range/$chainType/$chainId/$poolId",
        ));

    let get_liquity_v2_collaterals = v2_filter
        .clone()
        .and(warp::path!(
            "liquity-v2" / ChainType / i32 / String / "collaterals"
        ))
        .and_then(liquity_v2::get_collaterals)
        .with(trace_route_success(
            "/v2/liquity-v2/$chainType/$chainId/$brand/collaterals",
        ));

    let get_data_hashes = v2_filter
        .clone()
        .and(warp::path!("data-hashes" / ChainType / i32 / B256))
        .and(warp::query::<data_hashes::Query>())
        .and_then(data_hashes::get_data_hashes)
        .with(trace_route_success(
            "/v2/data-hashes/$chainType/$chainId/$campaignId",
        ));

    let get_gmx_v1_collaterals = v2_filter
        .clone()
        .and(warp::path!(
            "gmx-v1" / ChainType / i32 / String / "collaterals"
        ))
        .and_then(gmx_v1::get_collaterals)
        .with(trace_route_success(
            "/v2/gmx-v1/$chainType/$chainId/$brand/collaterals",
        ));

    let get_aave_v3_collaterals = v2_filter
        .clone()
        .and(warp::path!(
            "aave-v3" / ChainType / i32 / String / Address / "collaterals"
        ))
        .and_then(aave_v3::get_collaterals)
        .with(trace_route_success(
            "/v2/aave-v3/$chainType/$chainId/$brand/$market/collaterals",
        ));

    let get_fungible_assets_data = v2_filter
        .clone()
        .and(warp::path!("fungible-assets" / ChainType / i32 / Address))
        .and_then(fungible_assets::get_fungible_asset_data)
        .with(trace_route_success(
            "/v2/fungible-assets/$chainType/$chainId/$address",
        ));

    get_reward_campaigns
        .or(get_point_campaigns)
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
        .or(get_aave_v3_collaterals)
        .or(get_fungible_assets_data)
}
