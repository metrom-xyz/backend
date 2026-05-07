mod db;
mod routes;
mod types;

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    http::{Method, header},
    routing::get,
};
use metrom_resolver_client::ResolverClient;
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::{
    db::Db,
    types::{CallContext, Config},
};

const RESOLVER_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Metrom metrics API",
        description = "API to fetch generic usage metrics for Metrom",
        contact(name = "Metrom team", email = "tech@metrom.xyz",)
    ),
    nest((path = "/v1", api = routes::v1::ApiDoc))
)]
struct ApiDoc;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not get database connection pool");

    let call_context = Arc::new(CallContext {
        db,
        resolver: ResolverClient::new(config.resolver_endpoint, RESOLVER_TIMEOUT)
            .map(Arc::new)
            .expect("Could not instantiate resolver client"),
        supported_chains: config.supported_chains,
    });

    let v1_router = Router::new().route("/base", get(routes::v1::base::get_base));

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET])
        .allow_headers([header::CONTENT_TYPE])
        .max_age(Duration::from_secs(600));

    let app = Router::new()
        .nest("/v1", v1_router)
        .merge(SwaggerUi::new("/swagger-ui").url("/api-doc.json", ApiDoc::openapi()))
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(call_context);

    tracing::info!("Running server");

    let listener = tokio::net::TcpListener::bind((config.api.host, config.api.port))
        .await
        .expect("Could not bind to address");
    axum::serve(listener, app)
        .await
        .expect("Server crashed");
}
