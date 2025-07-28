mod constants;
mod db;
mod routes;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use metrom_commons::{
    subgraphs::{
        amms::{
            TicksAmmSubgraphClient, algebra_integral::AlgebraIntegralSubgraphClient,
            carbon::CarbonSubgraphClient, croc::CrocSubgraphClient,
            pancake_v3::PancakeV3SubgraphClient, uniswap_v3::UniswapV3SubgraphClient,
            velodrome::VelodromeSubgraphClient,
        },
        metrom::MetromSubgraphClient,
    },
    types::amm::Amm,
    warp::handle_rejection,
};
use metrom_resolver_client::{ByChainTypeAndId, ResolverClient};
use types::{ChainContext, Config};
use utoipa::OpenApi;
use utoipa_swagger_ui::Config as SwaggerUiConfig;
use warp::Filter;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    db::Db,
    types::CallContext,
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
        (path = "/v1", api = routes::v1::ApiDoc),
        (path = "/v2", api = routes::v2::ApiDoc)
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

    let mut chain_context: ByChainTypeAndId<ChainContext> = HashMap::new();
    for (chain_id, chain_config) in config.chains.into_iter() {
        let mut ticks_amm_subgraph_clients: HashMap<String, Box<dyn TicksAmmSubgraphClient>> =
            HashMap::new();
        for (brand, dex) in chain_config.concentrated_liquidity_dexes.into_iter() {
            ticks_amm_subgraph_clients.insert(
                brand.clone(),
                match dex.amm {
                    Amm::UniswapV3 => Box::new(
                        UniswapV3SubgraphClient::new(
                            brand,
                            dex.subgraph_url,
                            SUBGRAPH_TIMEOUT,
                            SUBGRAPH_MAX_RPS,
                            SUBGRAPH_PAGE_SIZE,
                        )
                        .expect("Could not instantiate Uniswap v3 subgraph client"),
                    ),
                    Amm::AlgebraIntegral => Box::new(
                        AlgebraIntegralSubgraphClient::new(
                            brand,
                            dex.subgraph_url,
                            SUBGRAPH_TIMEOUT,
                            SUBGRAPH_MAX_RPS,
                            SUBGRAPH_PAGE_SIZE,
                        )
                        .expect("Could not instantiate Algebra Integral subgraph client"),
                    ),
                    Amm::Croc => Box::new(
                        CrocSubgraphClient::new(
                            brand,
                            dex.subgraph_url,
                            SUBGRAPH_TIMEOUT,
                            SUBGRAPH_MAX_RPS,
                            SUBGRAPH_PAGE_SIZE,
                        )
                        .expect("Could not instantiate Croc subgraph client"),
                    ),
                    Amm::Carbon => Box::new(
                        CarbonSubgraphClient::new(
                            brand,
                            dex.subgraph_url,
                            SUBGRAPH_TIMEOUT,
                            SUBGRAPH_MAX_RPS,
                            SUBGRAPH_PAGE_SIZE,
                        )
                        .expect("Could not instantiate Carbon subgraph client"),
                    ),
                    Amm::Velodrome => Box::new(
                        VelodromeSubgraphClient::new(
                            brand,
                            dex.subgraph_url,
                            SUBGRAPH_TIMEOUT,
                            SUBGRAPH_MAX_RPS,
                            SUBGRAPH_PAGE_SIZE,
                        )
                        .expect("Could not instantiate Velodrome subgraph client"),
                    ),
                    Amm::PancakeV3 => Box::new(
                        PancakeV3SubgraphClient::new(
                            brand,
                            dex.subgraph_url,
                            SUBGRAPH_TIMEOUT,
                            SUBGRAPH_MAX_RPS,
                            SUBGRAPH_PAGE_SIZE,
                        )
                        .expect("Could not instantiate Pancake v3 subgraph client"),
                    ),
                    amm => {
                        panic!("AMM {amm} is not supported");
                    }
                },
            );
        }
        let ticks_amm_subgraph_clients = Arc::new(ticks_amm_subgraph_clients);

        chain_context
            .entry(chain_config.r#type)
            .or_default()
            .insert(
                chain_id,
                ChainContext {
                    pools_minimum_usd_tvl: chain_config.pools_minimum_usd_tvl,
                    metrom_subgraph_client: MetromSubgraphClient::new(
                        chain_config.metrom_subgraph_url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )
                    .map(Arc::new)
                    .expect("Could not instantiate Metrom subgraph client"),
                    ticks_amm_subgraph_clients,
                },
            );
    }

    let call_context = Arc::new(CallContext {
        db,
        resolver: ResolverClient::new(config.resolver_endpoint, RESOLVER_TIMEOUT)
            .map(Arc::new)
            .expect("Could not instantiate resolver client"),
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

    warp::serve(
        get_swagger_json
            .or(get_swagger_ui)
            .or(routes::v1::get_routes(global_filter.clone()))
            .or(routes::v2::get_routes(global_filter))
            .recover(handle_rejection)
            .with(cors),
    )
    .run((config.api.host, config.api.port))
    .await;
}
