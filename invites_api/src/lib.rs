mod db;
mod jwt;
mod routes;
mod types;

use std::sync::Arc;

use metrom_commons::warp::{handle_rejection, trace_route};
use utoipa::OpenApi;
use utoipa_swagger_ui::Config as SwaggerUiConfig;
use warp::Filter;

use crate::{
    db::Db,
    jwt::Jwt,
    types::{CallContext, Config},
};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Invites API",
        description = "Invites API",
        contact(name = "Metrom team", email = "tech@metrom.xyz",)
    ),
    nest((path = "/v1", api = routes::v1::ApiDoc)),
)]
struct ApiDoc;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db)
        .await
        .map(Arc::new)
        .expect("Could not get database");

    let call_context = Arc::new(CallContext {
        db: db.clone(),
        jwt: Jwt::new(config.api.jwt_secret, config.api.exp_deadline_seconds).unwrap(),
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
            .or(routes::v1::get_routes(global_filter))
            .with(cors)
            .recover(handle_rejection)
            .with(trace_route()),
    )
    .run((config.api.host, config.api.port))
    .await;
}
