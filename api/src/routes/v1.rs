use utoipa::OpenApi;

pub mod activities;
pub mod campaigns;
pub mod claims;
pub mod error;
pub mod fee_tokens;
pub mod kpi_measurements;
pub mod leaderboards;
pub mod liquidity_density_breakdowns;
pub mod pools;
pub mod reward_tokens;

#[derive(OpenApi)]
#[openapi(
    paths(
        pools::get_pools,
        campaigns::get_campaigns,
        campaigns::get_campaign,
        reward_tokens::get_reward_tokens,
        activities::get_activities,
        claims::get_claims,
        claims::get_reimbursements,
        kpi_measurements::get_kpi_measurements,
        leaderboards::get_leaderboards,
        liquidity_density_breakdowns::get_liquidity_density_breakdowns
    ),
    tags((name = "v1", description = "V1 APIs"))
)]
pub struct ApiDoc;
