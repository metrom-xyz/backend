pub mod aave_v3;
pub mod activities;
pub mod amm_pools;
pub mod campaigns;
pub mod claims;
pub mod data_hashes;
pub mod erc4626_vaults;
pub mod fee_tokens;
pub mod fungible_assets;
pub mod gmx_v1;
pub mod kpi_measurements;
pub mod leaderboards;
pub mod liquity_v2;
pub mod odyssey;
pub mod projects;
pub mod reward_tokens;
pub mod ticks;

use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType};
use utoipa::OpenApi;
use warp::{Filter, filters::BoxedFilter};

use crate::types::call_context::CallContext;

#[derive(OpenApi)]
#[openapi(paths(
    campaigns::rewards::get_reward_campaigns,
    campaigns::points::get_point_campaigns,
    campaigns::get_campaign,
    campaigns::rewards::get_reward_campaign_items,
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
    aave_v3::get_usd_net_supply,
    fungible_assets::get_fungible_asset_data,
    projects::get_projects,
    odyssey::get_assets,
    erc4626_vaults::get_protocols,
    erc4626_vaults::get_vaults,
    erc4626_vaults::get_vault,
))]
pub struct ApiDoc;

pub fn get_routes(
    global_filter: BoxedFilter<(Arc<CallContext>,)>,
) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
    let v2_filter = global_filter.and(warp::get()).and(warp::path("v2"));

    let get_reward_campaigns = v2_filter
        .clone()
        .and(warp::query::<campaigns::rewards::GetRewardCampaignsQuery>())
        .and(warp::path!("campaigns" / "rewards"))
        .and_then(campaigns::rewards::get_reward_campaigns)
        .boxed();

    let get_reward_campaign_items = v2_filter
        .clone()
        .and(warp::query::<campaigns::rewards::GetRewardCampaignItemsQuery>())
        .and(warp::path!(
            "campaigns" / "rewards" / ChainType / i32 / B256 / "items"
        ))
        .and_then(campaigns::rewards::get_reward_campaign_items)
        .boxed();

    let get_point_campaigns = v2_filter
        .clone()
        .and(warp::query::<campaigns::points::GetPointCampaignsQuery>())
        .and(warp::path!("campaigns" / "points"))
        .and_then(campaigns::points::get_point_campaigns)
        .boxed();

    let get_campaign = v2_filter
        .clone()
        .and(warp::path!("campaigns" / ChainType / i32 / String))
        .and(warp::query::<campaigns::GetCampaignQuery>())
        .and_then(campaigns::get_campaign)
        .boxed();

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
        .boxed();

    let get_amm_pool = v2_filter
        .clone()
        .and(warp::path!("amm-pools" / ChainType / i32 / AmmPoolId))
        .and_then(amm_pools::get_amm_pool)
        .boxed();

    let get_amm_pool_liquidities_by_addresses = v2_filter
        .clone()
        .and(warp::path!(
            "amm-pools" / ChainType / i32 / AmmPoolId / "liquidities-by-addresses"
        ))
        .and(warp::query::<amm_pools::GetPoolLiquiditiesByAddressesQuery>())
        .and_then(amm_pools::get_amm_pool_liquidities_by_addresses)
        .boxed();

    let get_reward_tokens = v2_filter
        .clone()
        .and(warp::path!("reward-tokens" / ChainType / i32))
        .and_then(reward_tokens::get_reward_tokens)
        .boxed();

    let get_fee_tokens = v2_filter
        .clone()
        .and(warp::path!("fee-tokens" / ChainType / i32))
        .and_then(fee_tokens::get_fee_tokens)
        .boxed();

    let get_activities = v2_filter
        .clone()
        .and(warp::path!("activities" / ChainType / i32 / Address))
        .and(warp::query::<activities::Query>())
        .and_then(activities::get_activities)
        .boxed();

    let get_claims = v2_filter
        .clone()
        .and(warp::path!("claims" / Address))
        .and(warp::query::<claims::GetClaimsQuery>())
        .and_then(claims::get_claims)
        .boxed();

    let get_claim_accounts = v2_filter
        .clone()
        .and(warp::path!("claims" / "accounts"))
        .and_then(claims::get_claim_accounts)
        .boxed();

    let get_reimbursements = v2_filter
        .clone()
        .and(warp::path!("reimbursements" / Address))
        .and_then(claims::get_reimbursements)
        .boxed();

    let get_kpi_measurements = v2_filter
        .clone()
        .and(warp::path!("kpi-measurements" / ChainType / i32 / B256))
        .and(warp::query::<kpi_measurements::Query>())
        .and_then(kpi_measurements::get_kpi_measurements)
        .boxed();

    let get_leaderboards = v2_filter
        .clone()
        .and(warp::path!("leaderboards" / ChainType / i32 / String))
        .and(warp::query::<leaderboards::Query>())
        .and_then(leaderboards::get_leaderboards)
        .boxed();

    let get_initialized_ticks = v2_filter
        .clone()
        .and(warp::path!(
            "initialized-ticks" / ChainType / i32 / AmmPoolId
        ))
        .and(warp::query::<ticks::InitializedTicksQuery>())
        .and_then(ticks::get_initialized_ticks)
        .boxed();

    let get_liquidity_in_range = v2_filter
        .clone()
        .and(warp::path!(
            "liquidities-in-range" / ChainType / i32 / AmmPoolId
        ))
        .and(warp::query::<ticks::LiquidityInRangeQuery>())
        .and_then(ticks::get_liquidity_in_range)
        .boxed();

    let get_liquity_v2_collaterals = v2_filter
        .clone()
        .and(warp::path!(
            "liquity-v2" / ChainType / i32 / String / "collaterals"
        ))
        .and_then(liquity_v2::get_collaterals)
        .boxed();

    let get_data_hashes = v2_filter
        .clone()
        .and(warp::path!("data-hashes" / ChainType / i32 / B256))
        .and(warp::query::<data_hashes::Query>())
        .and_then(data_hashes::get_data_hashes)
        .boxed();

    let get_gmx_v1_collaterals = v2_filter
        .clone()
        .and(warp::path!(
            "gmx-v1" / ChainType / i32 / String / "collaterals"
        ))
        .and_then(gmx_v1::get_collaterals)
        .boxed();

    let get_aave_v3_collaterals = v2_filter
        .clone()
        .and(warp::path!(
            "aave-v3" / ChainType / i32 / String / Address / "collaterals"
        ))
        .and_then(aave_v3::get_collaterals)
        .boxed();

    let get_aave_usd_net_supply = v2_filter
        .clone()
        .and(warp::path!(
            "aave-v3" / ChainType / i32 / String / Address / "usd-net-supplies"
        ))
        .and(warp::query::<aave_v3::UsdNetSupplyQuery>())
        .and_then(aave_v3::get_usd_net_supply)
        .boxed();

    let get_fungible_assets_data = v2_filter
        .clone()
        .and(warp::path!("fungible-assets" / ChainType / i32 / Address))
        .and_then(fungible_assets::get_fungible_asset_data)
        .boxed();

    let get_projects = v2_filter
        .clone()
        .and(warp::path!("projects"))
        .and_then(projects::get_projects)
        .boxed();

    let get_odyssey_assets = v2_filter
        .clone()
        .and(warp::path!(
            "odyssey" / ChainType / i32 / String / i32 / "assets"
        ))
        .and_then(odyssey::get_assets)
        .boxed();

    let get_erc4626_protocols = v2_filter
        .clone()
        .and(warp::path!("erc4626-protocols" / ChainType / i32))
        .and_then(erc4626_vaults::get_protocols)
        .boxed();

    let get_erc4626_vaults = v2_filter
        .clone()
        .and(warp::path!(
            "erc4626-protocols" / ChainType / i32 / String / "vaults"
        ))
        .and_then(erc4626_vaults::get_vaults)
        .boxed();

    let get_erc4626_vault = v2_filter
        .clone()
        .and(warp::path!(
            "erc4626-protocols" / ChainType / i32 / String / "vaults" / Address
        ))
        .and_then(erc4626_vaults::get_vault)
        .boxed();

    get_reward_campaigns
        .or(get_point_campaigns)
        .or(get_reward_campaign_items)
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
        .or(get_aave_usd_net_supply)
        .or(get_fungible_assets_data)
        .or(get_projects)
        .or(get_odyssey_assets)
        .or(get_erc4626_protocols)
        .or(get_erc4626_vaults)
        .or(get_erc4626_vault)
        .boxed()
}
