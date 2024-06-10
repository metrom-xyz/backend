mod cache;
mod constants;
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

macro_rules! unwrap_res_or_exit_with_message {
    ($res:expr, $before_exit:expr) => {{
        let result = $res;
        if let Err(err) = result {
            $before_exit(err);
            std::process::exit(1);
        } else {
            result.unwrap()
        }
    }};
}

macro_rules! unwrap_opt_or_exit_with_message {
    ($res:expr, $before_exit:expr) => {{
        let result = $res;
        if let None = result {
            $before_exit;
            std::process::exit(1);
        } else {
            result.unwrap()
        }
    }};
}

fn setup_tracing() {
    let tracing_env_filter = unwrap_res_or_exit_with_message!(
        EnvFilter::builder()
            .with_default_directive(LevelFilter::INFO.into())
            .from_env(),
        |err| println!("Could not setup tracing env filter: {err:?}")
    );

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();

    unwrap_res_or_exit_with_message!(
        tracing::subscriber::set_global_default(subscriber),
        |err| println!("Could not setup global subscriber for tracing purposes: {err:?}")
    )
}

async fn get_config() -> Config {
    let path = if let Some(alt_config_path) = env::var("CONFIG_PATH").ok() {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        path
    } else {
        unwrap_opt_or_exit_with_message!(
            directories::ProjectDirs::from("xyz", "metrom", "backend")
                .map(|dirs| PathBuf::from(dirs.config_dir())),
            tracing::error!("Could not get base project directory")
        )
    };

    let path = unwrap_opt_or_exit_with_message!(
        path.to_str(),
        tracing::error!("Could not convert config path to string")
    );

    tracing::info!("Reading config at path {}", path);
    let file = unwrap_res_or_exit_with_message!(File::open(path), |err| tracing::error!(
        "Could not open config file at path {}: {:?}",
        path,
        err
    ));

    unwrap_res_or_exit_with_message!(serde_yaml::from_reader(file), |err| tracing::error!(
        "Could not deserialize config file at path {}: {:?}",
        path,
        err
    ))
}

pub async fn start() {
    setup_tracing();

    let config = get_config().await;

    let db = unwrap_res_or_exit_with_message!(
        Db::connect(&config.db).await,
        |err| tracing::error!(error=?err, "Could not get database connection pool")
    );

    let token_prices_provider = unwrap_res_or_exit_with_message!(
        TokenPricesProvider::new(),
        |err| tracing::error!(error=?err, "Could not get token prices provider")
    );

    let metrom_subgraph_client = unwrap_res_or_exit_with_message!(
        MetromSubgraphClient::new(config.api.subgraphs.metrom).map(Arc::new),
        |err| tracing::error!(error= ?err, "Could not instantiate Metrom subgraph client")
    );

    let mut amm_subgraph_clients = vec![];
    for (amm, url) in config.api.subgraphs.amms.into_iter() {
        let client = unwrap_res_or_exit_with_message!(
            AmmSubgraphClient::new(amm.clone(), url.clone()).map(Arc::new),
            |err| tracing::error!(error = ?err, amm, "Could not instantiate subgraph client for AMM")
        );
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
