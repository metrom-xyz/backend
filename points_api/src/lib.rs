mod db;
mod routes;
mod types;

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    http::{Method, StatusCode, header},
    routing::get,
};
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::{
    db::Db,
    types::{AppState, Config},
};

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

    let mut api_doc = ApiDoc::openapi();
    api_doc.info.title = "Metrom multi-tenant points API".to_string();

    let brands = config
        .brands
        .into_iter()
        .map(|(slug, brand)| (slug, Arc::new(brand)))
        .collect();

    let state = Arc::new(AppState { db, brands });

    let v1_router = Router::new()
        .route(
            "/points/leaderboard",
            get(routes::v1::points::get_leaderboard),
        )
        .route(
            "/points/users/{user}",
            get(routes::v1::points::get_user_points),
        )
        .route(
            "/points/campaigns",
            get(routes::v1::points::get_campaign_distributions),
        )
        .route(
            "/points/distributions-in-range",
            get(routes::v1::points::get_distributions_in_range),
        )
        .route(
            "/liquidity-land/users",
            get(routes::v1::liquidity_land::get_accounts),
        );

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET])
        .allow_headers([header::CONTENT_TYPE])
        .max_age(Duration::from_secs(600));

    let app = Router::new()
        .route("/health", get(|| async { StatusCode::OK }))
        .nest("/api/v1", v1_router)
        .merge(SwaggerUi::new("/swagger-ui").url("/api-doc.json", api_doc))
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state);

    tracing::info!("Running server");

    let listener = tokio::net::TcpListener::bind((config.host, config.port))
        .await
        .expect("Could not bind to address");
    axum::serve(listener, app)
        .await
        .expect("Server crashed");
}
