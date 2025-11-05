mod db;
mod routes;
mod types;

use std::{sync::Arc, time::Duration};

use metrom_commons::warp::{handle_rejection, trace_route};
use metrom_resolver_client::ResolverClient;
use types::Config;
use utoipa::OpenApi;
use utoipa_swagger_ui::Config as SwaggerUiConfig;
use warp::Filter;

use crate::{db::Db, types::CallContext};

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

    let swagger_ui_config = Arc::new(SwaggerUiConfig::from("/api-doc.json"));

    let openapi = ApiDoc::openapi();
    let get_swagger_json = warp::path("api-doc.json")
        .and(warp::get())
        .map(move || warp::reply::json(&openapi));

    let get_swagger_ui = warp::path("swagger-ui")
        .and(warp::get())
        .and(warp::path::full())
        .and(warp::path::tail())
        .and(warp::any().map(move || swagger_ui_config.clone()))
        .and_then(routes::documentation::serve_swagger_ui);

    let global_filter = warp::any().map(move || call_context.clone()).boxed();

    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(warp::http::Method::GET)
        .allow_header("Content-Type")
        .max_age(600);

    warp::serve(
        get_swagger_json
            .or(get_swagger_ui)
            .or(routes::v1::get_routes(global_filter.clone()))
            .with(cors)
            .recover(handle_rejection)
            .with(trace_route()),
    )
    .run((config.api.host, config.api.port))
    .await;
}
