mod cache;
mod constants;
mod db;
mod pool_info_provider;
mod routes;
mod subgraph;
mod token_prices_provider;
mod types;

use std::{collections::HashMap, env, fs::File, io, path::PathBuf, sync::Arc};

use thiserror::Error;
use tracing::subscriber::SetGlobalDefaultError;
use tracing_subscriber::{
    filter::{FromEnvError, LevelFilter},
    EnvFilter, FmtSubscriber,
};
use types::Config;
use warp::Filter;

use crate::{
    db::Db,
    pool_info_provider::PoolInfoProvider,
    routes::{
        campaigns::GetCampaignsQuery, claims::GetClaimsQuery, token_prices::GetTokenPricesQuery,
    },
    subgraph::{AmmSubgraphClient, MetromSubgraphClient},
    token_prices_provider::TokenPricesProvider,
    types::{CallContext, ChainContext},
};

macro_rules! unwrap_or_exit_with_message {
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

#[derive(Error, Debug)]
enum SetupTracingError {
    #[error("Could not setup env filter")]
    EnvFilter(#[source] FromEnvError),
    #[error("Could not setup global default subscriber")]
    Subscriber(#[source] SetGlobalDefaultError),
}

fn setup_tracing() -> Result<(), SetupTracingError> {
    let tracing_env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
        .map_err(SetupTracingError::EnvFilter)?;

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();

    tracing::subscriber::set_global_default(subscriber).map_err(SetupTracingError::Subscriber)
}

#[derive(Error, Debug)]
enum GetConfigError {
    #[error("Could not get base project dir")]
    ProjectDir,
    #[error("Could not open config file")]
    Open(#[source] io::Error),
    #[error("Could not deserialize config")]
    Deserialize(#[source] serde_yaml::Error),
}

async fn get_config() -> Result<Config, GetConfigError> {
    let path = if let Some(alt_config_path) = env::var("CONFIG_PATH").ok() {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        path
    } else {
        directories::ProjectDirs::from("xyz", "metrom", "backend")
            .map(|dirs| PathBuf::from(dirs.config_dir()))
            .ok_or(GetConfigError::ProjectDir)?
    };

    tracing::info!(path = path.to_str(), "Reading config");
    let file = File::open(path).map_err(GetConfigError::Open)?;

    serde_yaml::from_reader(file).map_err(GetConfigError::Deserialize)
}

pub async fn start() {
    unwrap_or_exit_with_message!(setup_tracing(), |err| println!(
        "Could not setup tracing: {:?}",
        err
    ));

    let config = unwrap_or_exit_with_message!(
        get_config().await,
        |err| tracing::error!(error=?err,"Could not read config")
    );

    let db = unwrap_or_exit_with_message!(
        Db::connect(&config.db).await,
        |err| tracing::error!(error=?err, "Could not get database connection pool")
    );

    let token_prices_provider = unwrap_or_exit_with_message!(
        TokenPricesProvider::new(),
        |err| tracing::error!(error=?err, "Could not get token prices provider")
    );

    let mut chain_call_contexts = HashMap::<String, CallContext>::new();
    for (chain_id, chain_config) in config.api.chain_configs {
        let metrom_subgraph_client = unwrap_or_exit_with_message!(
            MetromSubgraphClient::new(chain_config.subgraphs.metrom).map(Arc::new),
            |err| tracing::error!(error= ?err, "Could not instantiate Metrom subgraph client")
        );

        let mut amm_subgraph_clients = vec![];
        for (amm, url) in chain_config.subgraphs.amms.into_iter() {
            amm_subgraph_clients.push(
                unwrap_or_exit_with_message!(
                    AmmSubgraphClient::new(amm.clone(), url.clone()).map(Arc::new),
                    |err| tracing::error!(error = ?err, amm, "Could not instantiate subgraph client for AMM")
                ),
            );
        }

        chain_call_contexts.insert(
            chain_config.name.clone(),
            CallContext {
                chain: ChainContext {
                    id: chain_id,
                    name: chain_config.name,
                },
                db: db.clone(),
                metrom_subgraph_client,
                pool_info_provider: PoolInfoProvider::new(amm_subgraph_clients),
                token_prices_provider: token_prices_provider.clone(),
            },
        );
    }

    let base = warp::path::param::<String>().and_then(move |passed_chain_name| {
        let maybe_call_context = chain_call_contexts.get(&passed_chain_name).cloned();
        async move {
            if let Some(call_context) = maybe_call_context {
                Ok(call_context)
            } else {
                Err(warp::reject::not_found())
            }
        }
    });

    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(warp::http::Method::GET)
        .allow_header("Content-Type")
        .max_age(600);

    let get_claims = base
        .clone()
        .and(warp::get())
        .and(warp::path("claims"))
        .and(warp::path::end())
        .and(warp::query::<GetClaimsQuery>())
        .and_then(routes::claims::get_claims);

    let get_token_prices = base
        .clone()
        .and(warp::get())
        .and(warp::path("tokens"))
        .and(warp::path("prices"))
        .and(warp::path::end())
        .and(warp::query::<GetTokenPricesQuery>())
        .and_then(routes::token_prices::get_token_prices);

    let get_campaigns = base
        .clone()
        .and(warp::get())
        .and(warp::path("campaigns"))
        .and(warp::path::end())
        .and(warp::query::<GetCampaignsQuery>())
        .and_then(routes::campaigns::get_campaigns);

    let get_whitelisted_reward_token = base
        .and(warp::get())
        .and(warp::path("whitelisted-reward-tokens"))
        .and(warp::path::end())
        .and_then(routes::whitelisted_reward_tokens::get_whitelisted_reward_tokens);

    warp::serve(
        get_claims
            .or(get_token_prices)
            .or(get_campaigns)
            .or(get_whitelisted_reward_token)
            .with(cors),
    )
    .run((config.api.host, config.api.port))
    .await;
}
