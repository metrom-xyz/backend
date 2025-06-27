use utoipa::OpenApi;

pub mod activities;
pub mod amm_pools;
pub mod campaigns;
pub mod claims;
pub mod data_hashes;
pub mod fee_tokens;
pub mod gmx_v1;
pub mod kpi_measurements;
pub mod leaderboards;
pub mod liquity_v2;
pub mod reward_tokens;
pub mod ticks;

#[derive(OpenApi)]
#[openapi(
    paths(
        amm_pools::get_amm_pools,
        amm_pools::get_amm_pool,
        amm_pools::get_amm_pool_liquidities_by_addresses,
        campaigns::get_campaigns,
        campaigns::get_campaign,
        reward_tokens::get_reward_tokens,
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
    ),
    tags((name = "v1", description = "V1 APIs"))
)]
pub struct ApiDoc;
