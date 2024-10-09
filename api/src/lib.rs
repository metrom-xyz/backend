mod commons;
mod db;
mod error;
mod routes;
mod subgraph;
mod types;

use std::{collections::HashMap, env, fs::File, path::PathBuf, sync::Arc, time::Duration};

use error::handle_rejection;
use routes::{
    campaigns::{GetCampaignQuery, GetCampaignsQuery},
    reimboursements::GetReimboursementsQuery,
    whitelisted_reward_tokens::GetWhitelistedRewardTokensQuery,
};
use subgraph::MetromSubgraphClient;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};
use types::Config;
use warp::Filter;

use crate::{
    db::Db,
    routes::{activities::GetActivitiesQuery, claims::GetClaimsQuery, pools::GetPoolsQuery},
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
    let file =
        File::open(path).unwrap_or_else(|_| panic!("Could not open config file at path {}", path));

    serde_yaml::from_reader(file)
        .unwrap_or_else(|_| panic!("Could not deserialize config file at path {path}"))
}

pub async fn start() {
    setup_tracing();

    let config = get_config().await;

    let db = Db::connect(&config.db)
        .await
        .expect("Could not get database connection pool");

    let mut metrom_subgraph_clients = HashMap::new();
    for (chain_id, subgraph_url) in config.api.subgraphs.metrom.into_iter() {
        let subgraph_client = MetromSubgraphClient::new(subgraph_url)
            .map(Arc::new)
            .expect("Could not instantiate Metrom subgraph client");
        metrom_subgraph_clients.insert(chain_id, subgraph_client);
    }

    let call_context = CallContext {
        db,
        metrom_subgraph_clients: Arc::new(metrom_subgraph_clients),
        stale_measurements_limit: Duration::from_secs(config.api.stale_measurements_seconds),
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
    let get_pools = warp::get()
        .and(warp::path("pools"))
        .and(warp::path::end())
        .and(warp::any().map(move || config.api.min_tvl_usd.clone()))
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetPoolsQuery>())
        .and_then(routes::pools::get_pools);

    let cloned_call_context = call_context.clone();
    let get_campaigns = warp::get()
        .and(warp::path("campaigns"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetCampaignsQuery>())
        .and_then(routes::campaigns::get_campaigns);

    let cloned_call_context = call_context.clone();
    let get_campaign = warp::get()
        .and(warp::path("campaign"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetCampaignQuery>())
        .and_then(routes::campaigns::get_campaign);

    let cloned_call_context = call_context.clone();
    let get_whitelisted_reward_tokens = warp::get()
        .and(warp::path("whitelisted-reward-tokens"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetWhitelistedRewardTokensQuery>())
        .and_then(routes::whitelisted_reward_tokens::get_whitelisted_reward_tokens);

    let cloned_call_context = call_context.clone();
    let get_activities = warp::get()
        .and(warp::path("activities"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetActivitiesQuery>())
        .and_then(routes::activities::get_activities);

    let cloned_call_context = call_context.clone();
    let get_reimboursements = warp::get()
        .and(warp::path("reimboursements"))
        .and(warp::path::end())
        .and(warp::any().map(move || cloned_call_context.clone()))
        .and(warp::query::<GetReimboursementsQuery>())
        .and_then(routes::reimboursements::get_reimboursements);

    warp::serve(
        get_claims
            .or(get_campaigns)
            .or(get_campaign)
            .or(get_pools)
            .or(get_whitelisted_reward_tokens)
            .or(get_activities)
            .or(get_reimboursements)
            .recover(handle_rejection)
            .with(cors)
            .with(warp::trace::request()),
    )
    .run((config.api.host, config.api.port))
    .await;
}
