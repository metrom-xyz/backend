pub mod aave_v3;
pub mod activities;
pub mod amm_pools;
pub mod campaigns;
pub mod claims;
pub mod data_hashes;
pub mod erc4626;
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

use axum::{Router, routing::get};
use utoipa::OpenApi;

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
    erc4626::get_vaults,
    erc4626::get_vault,
))]
pub struct ApiDoc;

pub fn router() -> Router<Arc<CallContext>> {
    Router::new()
        .route(
            "/campaigns/rewards",
            get(campaigns::rewards::get_reward_campaigns),
        )
        .route(
            "/campaigns/points",
            get(campaigns::points::get_point_campaigns),
        )
        .route(
            "/campaigns/rewards/{chain_type}/{chain_id}/{id}/items",
            get(campaigns::rewards::get_reward_campaign_items),
        )
        .route(
            "/campaigns/{chain_type}/{chain_id}/{id}",
            get(campaigns::get_campaign),
        )
        .route(
            "/amms/{chain_type}/{chain_id}/{dex}/pools",
            get(amm_pools::get_amm_pools),
        )
        .route(
            "/amms/{chain_type}/{chain_id}/pools/{id}",
            get(amm_pools::get_amm_pool),
        )
        .route(
            "/amms/{chain_type}/{chain_id}/pools/{id}/liquidities-by-addresses",
            get(amm_pools::get_amm_pool_liquidities_by_addresses),
        )
        .route(
            "/reward-tokens/{chain_type}/{chain_id}",
            get(reward_tokens::get_reward_tokens),
        )
        .route(
            "/fee-tokens/{chain_type}/{chain_id}",
            get(fee_tokens::get_fee_tokens),
        )
        .route(
            "/activities/{chain_type}/{chain_id}/{user}",
            get(activities::get_activities),
        )
        .route("/claims/accounts", get(claims::get_claim_accounts))
        .route("/claims/{user}", get(claims::get_claims))
        .route("/reimbursements/{user}", get(claims::get_reimbursements))
        .route(
            "/kpi-measurements/{chain_type}/{chain_id}/{campaign_id}",
            get(kpi_measurements::get_kpi_measurements),
        )
        .route(
            "/leaderboards/{chain_type}/{chain_id}/{campaign_id}",
            get(leaderboards::get_leaderboards),
        )
        .route(
            "/initialized-ticks/{chain_type}/{chain_id}/{pool_id}",
            get(ticks::get_initialized_ticks),
        )
        .route(
            "/liquidities-in-range/{chain_type}/{chain_id}/{pool_id}",
            get(ticks::get_liquidity_in_range),
        )
        .route(
            "/liquity-v2/{chain_type}/{chain_id}/{brand}/collaterals",
            get(liquity_v2::get_collaterals),
        )
        .route(
            "/data-hashes/{chain_type}/{chain_id}/{campaign_id}",
            get(data_hashes::get_data_hashes),
        )
        .route(
            "/gmx-v1/{chain_type}/{chain_id}/{brand}/collaterals",
            get(gmx_v1::get_collaterals),
        )
        .route(
            "/aave-v3/{chain_type}/{chain_id}/{brand}/{market}/collaterals",
            get(aave_v3::get_collaterals),
        )
        .route(
            "/aave-v3/{chain_type}/{chain_id}/{brand}/{market}/usd-net-supplies",
            get(aave_v3::get_usd_net_supply),
        )
        .route(
            "/fungible-assets/{chain_type}/{chain_id}/{address}",
            get(fungible_assets::get_fungible_asset_data),
        )
        .route("/projects", get(projects::get_projects))
        .route(
            "/odyssey/{chain_type}/{chain_id}/{brand}/{strategy_id}/assets",
            get(odyssey::get_assets),
        )
        .route(
            "/erc4626/{chain_type}/{chain_id}/{brand}/vaults",
            get(erc4626::get_vaults),
        )
        .route(
            "/erc4626/{chain_type}/{chain_id}/{brand}/vaults/{address}",
            get(erc4626::get_vault),
        )
}
