use utoipa::OpenApi;

pub mod activities;
pub mod campaigns;
pub mod claims;
pub mod error;
pub mod fee_tokens;
pub mod initialized_ticks;
pub mod kpi_measurements;
pub mod leaderboards;
pub mod amm_pools;
pub mod reward_tokens;
pub mod liquity_v2;

#[derive(OpenApi)]
#[openapi(
    paths(
        amm_pools::get_amm_pools,
        amm_pools::get_amm_pool,
        campaigns::get_campaigns,
        campaigns::get_campaign,
        reward_tokens::get_reward_tokens,
        activities::get_activities,
        claims::get_claims,
        claims::get_reimbursements,
        kpi_measurements::get_kpi_measurements,
        leaderboards::get_leaderboards,
        initialized_ticks::get_initialized_ticks,
        liquity_v2::get_collaterals,
    ),
    tags((name = "v1", description = "V1 APIs"))
)]
pub struct ApiDoc;
