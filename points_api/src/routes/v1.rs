use utoipa::OpenApi;

pub mod liquidity_land;
pub mod points;

#[derive(OpenApi)]
#[openapi(
    paths(
        points::get_user_points,
        points::get_campaign_distributions,
        points::get_leaderboard,
        points::get_distributions_in_range,
        liquidity_land::get_accounts
    ),
    tags((name = "v1", description = "V1 APIs"))
)]
pub struct ApiDoc;
