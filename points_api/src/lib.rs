mod db;
mod routes;
mod types;

use std::sync::Arc;

use metrom_commons::{
    types::address::Address,
    warp::{handle_rejection, trace_route},
};
use types::Config;
use utoipa::OpenApi;
use utoipa_swagger_ui::Config as SwaggerUiConfig;
use warp::Filter;

use crate::db::Db;

#[derive(OpenApi)]
#[openapi(
    info(contact(name = "Metrom team", email = "tech@metrom.xyz")),
    nest((path = "/api/v1", api = routes::v1::ApiDoc)),
)]
struct ApiDoc;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not get database connection pool");

    let swagger_ui_config = Arc::new(SwaggerUiConfig::from("/api-doc.json"));

    let mut api_doc = ApiDoc::openapi();
    api_doc.info.title = format!("Metrom {} points API", config.brand.name.clone());

    let get_swagger_json = warp::path("api-doc.json")
        .and(warp::get())
        .map(move || warp::reply::json(&api_doc));

    let get_swagger_ui = warp::path("swagger-ui")
        .and(warp::get())
        .and(warp::path::full())
        .and(warp::path::tail())
        .and(warp::any().map(move || swagger_ui_config.clone()))
        .and_then(routes::documentation::serve_swagger_ui);

    let global_filter = warp::any()
        .map(move || db.clone())
        .and(warp::any().map(move || config.brand.slug.clone()));

    let v1_filter = global_filter
        .and(warp::get())
        .and(warp::path("api"))
        .and(warp::path("v1"));

    let get_leaderboard = v1_filter
        .clone()
        .and(warp::path!("points" / "leaderboard"))
        .and(warp::query::<routes::v1::points::GetLeaderboardQuery>())
        .and_then(routes::v1::points::get_leaderboard);

    let get_user_points = v1_filter
        .clone()
        .and(warp::path!("points" / "users" / Address))
        .and_then(routes::v1::points::get_user_points);

    let get_campaign_distributions = v1_filter
        .clone()
        .and(warp::path!("points" / "campaigns"))
        .and(warp::query::<routes::v1::points::GetCampaignPointsQuery>())
        .and_then(routes::v1::points::get_campaign_distributions);

    let get_liquidity_land_accounts = v1_filter
        .clone()
        .and(warp::path!("liquidity-land" / "users"))
        .and(warp::any().map(move || config.brand.liquidity_land_endpoint.clone()))
        .and_then(routes::v1::liquidity_land::get_accounts);

    let get_distributions_in_range = v1_filter
        .clone()
        .and(warp::path!("points" / "distributions-in-range"))
        .and(warp::query::<
            routes::v1::points::GetDistributionsInRangeQuery,
        >())
        .and_then(routes::v1::points::get_distributions_in_range);

    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(warp::http::Method::GET)
        .allow_header("Content-Type")
        .max_age(600);

    warp::serve(
        get_swagger_json
            .or(get_swagger_ui)
            .or(get_user_points)
            .or(get_campaign_distributions)
            .or(get_leaderboard)
            .or(get_liquidity_land_accounts)
            .or(get_distributions_in_range)
            .with(cors)
            .recover(handle_rejection)
            .with(trace_route()),
    )
    .run((config.host, config.port))
    .await;
}
