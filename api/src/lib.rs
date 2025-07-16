mod constants;
mod db;
mod routes;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::primitives::{Address, B256};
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
    types::{amm::Amm, amm_pool_id::AmmPoolId},
    warp::{handle_rejection, trace_route_success},
};
use metrom_resolver_client::ResolverClient;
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

        chain_context.insert(
            chain_id,
            ChainContext {
                chain_id,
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
        .with(trace_route_success("/v1/amm-pools/$chainId/$dex"));

    let get_amm_pool = v1_filter
        .clone()
        .and(warp::path!("amm-pools" / i32 / AmmPoolId))
        .and_then(routes::v1::amm_pools::get_amm_pool)
        .with(trace_route_success("/v1/amm-pools/$chainId/$id"));

    let get_amm_pool_liquidities_by_addresses = v1_filter
        .clone()
        .and(warp::path!(
            "amm-pools" / i32 / AmmPoolId / "liquidities-by-addresses"
        ))
        .and(warp::query::<
            routes::v1::amm_pools::GetPoolLiquiditiesByAddressesQuery,
        >())
        .and_then(routes::v1::amm_pools::get_amm_pool_liquidities_by_addresses)
        .with(trace_route_success(
            "/v1/amm-pools/$chainId/$id/liquidities-by-addresses",
        ));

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
        .with(trace_route_success("/v1/campaigns/$chainId/$id"));

    let get_reward_tokens = v1_filter
        .clone()
        .and(warp::path!("reward-tokens" / i32))
        .and_then(routes::v1::reward_tokens::get_reward_tokens)
        .with(trace_route_success("/v1/reward-tokens/$chainId"));

    let get_fee_tokens = v1_filter
        .clone()
        .and(warp::path!("fee-tokens" / i32))
        .and_then(routes::v1::fee_tokens::get_fee_tokens)
        .with(trace_route_success("/v1/fee-tokens/$chainId"));

    let get_activities = v1_filter
        .clone()
        .and(warp::path!("activities" / i32 / Address))
        .and(warp::query::<routes::v1::activities::Query>())
        .and_then(routes::v1::activities::get_activities)
        .with(trace_route_success("/v1/activities/$chainId/$user"));

    let get_claims = v1_filter
        .clone()
        .and(warp::path!("claims" / Address))
        .and(warp::query::<routes::v1::claims::GetClaimsQuery>())
        .and_then(routes::v1::claims::get_claims)
        .with(trace_route_success("/v1/claims/$user"));

    let get_claim_accounts = v1_filter
        .clone()
        .and(warp::path!("claims" / "accounts"))
        .and_then(routes::v1::claims::get_claim_accounts)
        .with(trace_route_success("/v1/claims/accounts"));

    let get_reimbursements = v1_filter
        .clone()
        .and(warp::path!("reimbursements" / Address))
        .and_then(routes::v1::claims::get_reimbursements)
        .with(trace_route_success("/v1/reimbursements/$user"));

    let get_kpi_measurements = v1_filter
        .clone()
        .and(warp::path!("kpi-measurements" / i32 / B256))
        .and(warp::query::<routes::v1::kpi_measurements::Query>())
        .and_then(routes::v1::kpi_measurements::get_kpi_measurements)
        .with(trace_route_success(
            "/v1/kpi-measurements/$chainId/$campaignId",
        ));

    let get_leaderboards = v1_filter
        .clone()
        .and(warp::path!("leaderboards" / i32 / B256))
        .and(warp::query::<routes::v1::leaderboards::Query>())
        .and_then(routes::v1::leaderboards::get_leaderboards)
        .with(trace_route_success("/v1/leaderboards/$chainId/$campaignId"));

    let get_initialized_ticks = v1_filter
        .clone()
        .and(warp::path!("initialized-ticks" / i32 / AmmPoolId))
        .and(warp::query::<routes::v1::ticks::InitializedTicksQuery>())
        .and_then(routes::v1::ticks::get_initialized_ticks)
        .with(trace_route_success(
            "/v1/initialized-ticks/$chainId/$poolId",
        ));

    let get_liquidity_in_range = v1_filter
        .clone()
        .and(warp::path!("liquidities-in-range" / i32 / AmmPoolId))
        .and(warp::query::<routes::v1::ticks::LiquidityInRangeQuery>())
        .and_then(routes::v1::ticks::get_liquidity_in_range)
        .with(trace_route_success(
            "/v1/liquidities-in-range/$chainId/$poolId",
        ));

    let get_liquity_v2_collaterals = v1_filter
        .clone()
        .and(warp::path!("liquity-v2" / i32 / String / "collaterals"))
        .and_then(routes::v1::liquity_v2::get_collaterals)
        .with(trace_route_success(
            "/v1/liquity-v2/$chainId/$brand/collaterals",
        ));

    let get_data_hashes = v1_filter
        .clone()
        .and(warp::path!("data-hashes" / i32 / B256))
        .and(warp::query::<routes::v1::data_hashes::Query>())
        .and_then(routes::v1::data_hashes::get_data_hashes)
        .with(trace_route_success("/v1/data-hashes/$chainId/$campaignId"));

    let get_gmx_v1_collaterals = v1_filter
        .clone()
        .and(warp::path!("gmx-v1" / i32 / String / "collaterals"))
        .and_then(routes::v1::gmx_v1::get_collaterals)
        .with(trace_route_success(
            "/v1/gmx-v1/$chainId/$brand/collaterals",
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
            .or(get_amm_pool_liquidities_by_addresses)
            .or(get_reward_tokens)
            .or(get_fee_tokens)
            .or(get_activities)
            .or(get_claims)
            .or(get_claim_accounts)
            .or(get_reimbursements)
            .or(get_kpi_measurements)
            .or(get_leaderboards)
            .or(get_initialized_ticks)
            .or(get_liquidity_in_range)
            .or(get_liquity_v2_collaterals)
            .or(get_data_hashes)
            .or(get_gmx_v1_collaterals)
            .recover(handle_rejection)
            .with(cors),
    )
    .run((config.api.host, config.api.port))
    .await;
}
