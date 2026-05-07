mod clients;
mod constants;
mod db;
mod routes;
mod tasks;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use axum::{
    Router,
    http::{Method, header},
};
use metrom_commons::types::{ByChainTypeAndId, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use tokio::task::JoinSet;
use tower_http::{
    compression::CompressionLayer,
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};
use tracing::{Instrument, error_span};
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use crate::{
    clients::{turtle::TurtleApiClient, yield_seeker::YieldSeekerApiClient},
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
    nest((path = "/v2", api = routes::v2::ApiDoc)),
)]
struct ApiDoc;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.dbs.metronome, config.dbs.points_distributor)
        .await
        .map(Arc::new)
        .expect("Could not get database");

    let resolver = ResolverClient::new(config.resolver_endpoint, RESOLVER_TIMEOUT)
        .map(Arc::new)
        .expect("Could not instantiate resolver client");

    let mut turtle_supported_chains: Vec<i32> = vec![];
    let mut chain_context: ByChainTypeAndId<ChainContext> = HashMap::new();
    for (chain_type, chains) in config.chains.into_iter() {
        for (chain_id, chain_config) in chains.into_iter() {
            if chain_type == ChainType::Evm {
                turtle_supported_chains.push(chain_id);
            }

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

    let turtle = if let Some(turtle) = config.turtle {
        turtle_supported_chains.extend(turtle.additional_supported_chain_ids);
        Some(
            TurtleApiClient::new(
                turtle_supported_chains,
                turtle.supported_products,
                Duration::from_secs(turtle.cache_ttl_seconds),
            )
            .map(Arc::new)
            .expect("Could not instantiate Turtle client"),
        )
    } else {
        None
    };

    let yield_seeker = config.yield_seeker.map(|ys| {
        YieldSeekerApiClient::new(Duration::from_secs(ys.cache_ttl_seconds))
            .map(Arc::new)
            .expect("Could not instantiate YieldSeeker client")
    });

    let call_context = Arc::new(CallContext {
        db: db.clone(),
        resolver: resolver.clone(),
        turtle,
        yield_seeker,
        projects: config.projects,
        chain_context,
    });

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET])
        .allow_headers([header::CONTENT_TYPE])
        .max_age(Duration::from_secs(600));

    let app = Router::new()
        .nest("/v2", routes::v2::router())
        .merge(SwaggerUi::new("/swagger-ui").url("/api-doc.json", ApiDoc::openapi()))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(call_context);

    let mut tasks = JoinSet::new();
    tasks.spawn(
        tasks::start(config.schedules, db.clone(), resolver.clone())
            .instrument(error_span!("refresh-api-data-task")),
    );

    let host = config.api.host;
    let port = config.api.port;
    tasks.spawn(async move {
        let listener = tokio::net::TcpListener::bind((host, port))
            .await
            .expect("Could not bind to address");
        axum::serve(listener, app)
            .await
            .expect("Server crashed");
        Ok::<(), anyhow::Error>(())
    });

    if let Some(res) = tasks.join_next().await {
        panic!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
