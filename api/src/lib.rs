mod constants;
mod db;
mod macros;
mod routes;
mod tasks;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use futures::FutureExt;
use metrom_commons::{types::ByChainTypeAndId, warp::handle_rejection};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};
use utoipa::OpenApi;
use utoipa_swagger_ui::Config as SwaggerUiConfig;
use warp::Filter;

use crate::{
    db::Db,
    types::{
        call_context::{CallContext, ChainContext},
        config::Config,
    },
};

const RESOLVER_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Metrom API",
        description = "Metrom API",
        contact(name = "Metrom team", email = "tech@metrom.xyz",)
    ),
    nest(
        (path = "/v2", api = routes::v2::ApiDoc),
        (path = "/v3", api = routes::v3::ApiDoc)
    ),
)]
struct ApiDoc;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not get database connection pool");

    let resolver = ResolverClient::new(config.resolver_endpoint, RESOLVER_TIMEOUT)
        .map(Arc::new)
        .expect("Could not instantiate resolver client");

    let mut chain_context: ByChainTypeAndId<ChainContext> = HashMap::new();
    for (chain_type, chains) in config.chains.into_iter() {
        for (chain_id, chain_config) in chains.into_iter() {
            let mut data_sources_builder = DataSourcesRegistry::builder();

            data_sources_builder
                .with_metrom(chain_type, chain_id, chain_config.data_sources.metrom)
                .await
                .expect("Could not initialize Metrom data source");

            let data_sources = Arc::new(data_sources_builder.build());

            chain_context.entry(chain_type).or_default().insert(
                chain_id,
                ChainContext {
                    pools_minimum_usd_tvl: chain_config.pools_minimum_usd_tvl,
                    data_sources,
                },
            );
        }
    }

    let call_context = Arc::new(CallContext {
        db: db.clone(),
        resolver: resolver.clone(),
        chain_context,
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

    let mut tasks = JoinSet::new();
    tasks.spawn(
        tasks::start(config.schedules, db.clone(), resolver.clone())
            .instrument(error_span!("refresh-apr-data-task")),
    );

    tasks.spawn(
        warp::serve(
            get_swagger_json
                .or(get_swagger_ui)
                .or(routes::v2::get_routes(global_filter.clone()))
                .or(routes::v3::get_routes(global_filter))
                .with(cors)
                .recover(handle_rejection),
        )
        .run((config.api.host, config.api.port))
        .map(|_| Ok::<(), anyhow::Error>(())),
    );

    if let Some(res) = tasks.join_next().await {
        panic!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
