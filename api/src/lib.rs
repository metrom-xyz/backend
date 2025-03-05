mod db;
mod routes;
mod subgraph;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::primitives::{Address, B256};
use metrom_commons::tracing::warp::{handle_rejection, trace_route_success};
use metrom_resolver_client::ResolverClient;
use routes::v1::error::ApiError;
use subgraph::{
    concentrated_liquidity_amm::ConcentratedLiquidityAmmSubgraphClient,
    metrom::MetromSubgraphClient,
};
use types::{ChainContext, Config};
use utoipa::OpenApi;
use utoipa_swagger_ui::Config as SwaggerUiConfig;
use warp::Filter;

use crate::{db::Db, types::CallContext};

const RESOLVER_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Metrom API",
        description = "Metrom API",
        contact(name = "Metrom team", email = "tech@metrom.xyz",)
    ),
    nest(
        (path = "/v1", api = routes::v1::ApiDoc)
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

    let mut chain_context = HashMap::new();
    for (chain_id, chain_config) in config.chains.into_iter() {
        let mut concentrated_liquidity_amm_subgraph_clients = HashMap::new();
        for (dex, subgraph_url) in chain_config.concentrated_liquidity_dexes.into_iter() {
            concentrated_liquidity_amm_subgraph_clients.insert(
                dex.clone(),
                ConcentratedLiquidityAmmSubgraphClient::new(chain_id, dex.clone(), subgraph_url)
                    .unwrap_or_else(|err| panic!("Could not instantiate AMM subgraph client for concentrated liquidity dex {dex}: {err:?}")),
            );
        }
        let concentrated_liquidity_amm_subgraph_clients =
            Arc::new(concentrated_liquidity_amm_subgraph_clients);

        chain_context.insert(
            chain_id,
            ChainContext {
                pools_minimum_usd_tvl: chain_config.pools_minimum_usd_tvl,
                metrom_subgraph_client: MetromSubgraphClient::new(
                    chain_id,
                    chain_config.metrom_subgraph_url,
                )
                .map(Arc::new)
                .expect("Could not instantiate Metrom subgraph client"),
                concentrated_liquidity_amm_subgraph_clients,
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

    let get_swagger_json = warp::path("api-doc.json")
        .and(warp::get())
        .map(|| warp::reply::json(&ApiDoc::openapi()));

    let get_swagger_ui = warp::path("swagger-ui")
        .and(warp::get())
        .and(warp::path::full())
        .and(warp::path::tail())
        .and(warp::any().map(move || swagger_ui_config.clone()))
        .and_then(routes::documentation::serve_swagger_ui);

    let global_filter = warp::any().map(move || call_context.clone());

    let v1_filter = global_filter.and(warp::get()).and(warp::path("v1"));

    let get_amm_pools = v1_filter
        .clone()
        .and(warp::path!("amm-pools" / i32 / String))
        .and_then(|call_context, chain_id, dex_slug: String| async move {
            if dex_slug.parse::<Address>().is_err() {
                routes::v1::amm_pools::get_amm_pools(call_context, chain_id, dex_slug).await
            } else {
                Err(warp::reject())
            }
        })
        .with(trace_route_success("/v1/amm-pools/{chainId}/{dex}"));

    let get_amm_pool = v1_filter
        .clone()
        .and(warp::path!("amm-pools" / i32 / Address))
        .and_then(routes::v1::amm_pools::get_amm_pool)
        .with(trace_route_success("/v1/amm-pools/{chainId}/{address}"));

    let get_campaigns = v1_filter
        .clone()
        .and(warp::path!("campaigns"))
        .and(warp::query::<routes::v1::campaigns::GetCampaignsQuery>())
        .and_then(routes::v1::campaigns::get_campaigns)
        .with(trace_route_success("/v1/campaigns"));

    let get_campaign = v1_filter
        .clone()
        .and(warp::path!("campaigns" / i32 / B256))
        .and_then(routes::v1::campaigns::get_campaign)
        .with(trace_route_success("/v1/campaigns/{chainId}/{id}"));

    let get_reward_tokens = v1_filter
        .clone()
        .and(warp::path!("reward-tokens" / i32))
        .and_then(routes::v1::reward_tokens::get_reward_tokens)
        .with(trace_route_success("/v1/reward-tokens/{chainId}"));

    let get_fee_tokens = v1_filter
        .clone()
        .and(warp::path!("fee-tokens" / i32))
        .and_then(routes::v1::fee_tokens::get_fee_tokens)
        .with(trace_route_success("/v1/fee-tokens/{chainId}"));

    let get_activities = v1_filter
        .clone()
        .and(warp::path!("activities" / i32 / Address))
        .and(warp::query::<routes::v1::activities::Query>())
        .and_then(routes::v1::activities::get_activities)
        .with(trace_route_success("/v1/activities/{chainId}/{user}"));

    let get_claims = v1_filter
        .clone()
        .and(warp::path!("claims" / Address))
        .and(warp::query::<routes::v1::claims::GetClaimsQuery>())
        .and_then(routes::v1::claims::get_claims)
        .with(trace_route_success("/v1/claims/{user}"));

    let get_reimbursements = v1_filter
        .clone()
        .and(warp::path!("reimbursements" / Address))
        .and_then(routes::v1::claims::get_reimbursements)
        .with(trace_route_success("/v1/reimbursements/{user}"));

    let get_kpi_measurements = v1_filter
        .clone()
        .and(warp::path!("kpi-measurements" / i32 / B256))
        .and(warp::query::<routes::v1::kpi_measurements::Query>())
        .and_then(routes::v1::kpi_measurements::get_kpi_measurements)
        .with(trace_route_success(
            "/v1/kpi-measurements/{chainId}/{campaignId}",
        ));

    let get_leaderboards = v1_filter
        .clone()
        .and(warp::path!("leaderboards" / i32 / B256))
        .and(warp::query::<routes::v1::leaderboards::Query>())
        .and_then(routes::v1::leaderboards::get_leaderboards)
        .with(trace_route_success(
            "/v1/leaderboards/{chainId}/{campaignId}",
        ));

    let get_initialized_ticks = v1_filter
        .clone()
        .and(warp::path!("initialized-ticks" / i32 / Address))
        .and(warp::query::<routes::v1::ticks::InitializedTicksQuery>())
        .and_then(routes::v1::ticks::get_initialized_ticks)
        .with(trace_route_success(
            "/v1/initialized-ticks/{chainId}/{poolAddress}",
        ));

    let get_liquidity_in_range = v1_filter
        .clone()
        .and(warp::path!("liquidities-in-range" / i32 / Address))
        .and(warp::query::<routes::v1::ticks::LiquidityInRangeQuery>())
        .and_then(routes::v1::ticks::get_liquidity_in_range)
        .with(trace_route_success(
            "/v1/liquidities-in-range/{chainId}/{poolAddress}",
        ));

    let get_liquity_v2_collaterals = v1_filter
        .clone()
        .and(warp::path!("liquity-v2" / i32 / String / "collaterals"))
        .and_then(routes::v1::liquity_v2::get_collaterals)
        .with(trace_route_success(
            "/v1/liquity-v2/{chainId}/{brand}/collaterals",
        ));

    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(warp::http::Method::GET)
        .allow_header("Content-Type")
        .max_age(600);

    warp::serve(
        get_swagger_json
            .or(get_swagger_ui)
            .or(get_campaigns)
            .or(get_campaign)
            .or(get_amm_pools)
            .or(get_amm_pool)
            .or(get_reward_tokens)
            .or(get_fee_tokens)
            .or(get_activities)
            .or(get_claims)
            .or(get_reimbursements)
            .or(get_kpi_measurements)
            .or(get_leaderboards)
            .or(get_initialized_ticks)
            .or(get_liquidity_in_range)
            .or(get_liquity_v2_collaterals)
            .recover(handle_rejection::<ApiError>)
            .with(cors),
    )
    .run((config.api.host, config.api.port))
    .await;
}
