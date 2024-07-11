mod cache;
mod db;
mod pool_info_provider;
mod routes;
mod subgraph;
mod token_prices_provider;
mod types;

use std::{env, fs::File, path::PathBuf, sync::Arc};

use subgraph::MetromSubgraphClient;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};
use types::Config;
use warp::Filter;

use crate::{
    db::Db,
    pool_info_provider::PoolInfoProvider,
    routes::{campaigns::GetCampaignsQuery, claims::GetClaimsQuery},
    subgraph::AmmSubgraphClient,
    token_prices_provider::TokenPricesProvider,
    types::CallContext,
};

fn setup_tracing() {
    let tracing_env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
        .expect("Could not setup tracing env filter");

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();

    tracing::subscriber::set_global_default(subscriber)
        .expect("Could not setup global subscriber for tracing purposes")
}

async fn get_config() -> Config {
    let path = if let Ok(alt_config_path) = env::var("CONFIG_PATH") {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        path
    } else {
        directories::ProjectDirs::from("xyz", "metrom", "backend")
            .map(|dirs| PathBuf::from(dirs.config_dir()))
            .expect("Could not get base project directory")
    };

    let path = path
        .to_str()
        .expect("Could not convert config path to string");

    tracing::info!("Reading config at path {}", path);
    let file = File::open(path).expect(&format!("Could not open config file at path {}", path));

    serde_yaml::from_reader(file).expect(&format!(
        "Could not deserialize config file at path {}",
        path
    ))
}

pub async fn start() {
    setup_tracing();

    let config = get_config().await;

    let db = Db::connect(&config.db)
        .await
        .expect("Could not get database connection pool");

    let token_prices_provider =
        TokenPricesProvider::new().expect("Could not get token prices provider");

    let metrom_subgraph_client = MetromSubgraphClient::new(config.api.subgraphs.metrom)
        .map(Arc::new)
        .expect("Could not instantiate Metrom subgraph client");

    let mut amm_subgraph_clients = vec![];
    for (amm, url) in config.api.subgraphs.amms.into_iter() {
        let client = AmmSubgraphClient::new(amm.clone(), url.clone())
            .map(Arc::new)
            .expect(&format!(
                "Could not instantiate subgraph client for AMM {amm}"
            ));
        amm_subgraph_clients.push(client);
    }

    let call_context = CallContext {
        chain: config.api.chain,
        db,
        metrom_subgraph_client,
        pool_info_provider: PoolInfoProvider::new(amm_subgraph_clients),
        token_prices_provider: token_prices_provider.clone(),
        token_defillama_ids: config.api.token_defillama_ids,
    };

    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(warp::http::Method::GET)
        .allow_header("Content-Type")
        .max_age(600);

    let cloned_call_context = call_context.clone();
    let get_claims = warp::get()
        .and(warp::path("claims"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetClaimsQuery>())
        .and_then(routes::claims::get_claims);

    let cloned_call_context = call_context.clone();
    let get_campaigns = warp::get()
        .and(warp::path("campaigns"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetCampaignsQuery>())
        .and_then(routes::campaigns::get_campaigns);

    let cloned_call_context = call_context.clone();
    let get_whitelisted_reward_token = warp::get()
        .and(warp::path("whitelisted-reward-tokens"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and_then(routes::whitelisted_reward_tokens::get_whitelisted_reward_tokens);

    warp::serve(
        get_claims
            .or(get_campaigns)
            .or(get_whitelisted_reward_token)
            .with(cors),
    )
    .run((config.api.host, config.api.port))
    .await;
}
