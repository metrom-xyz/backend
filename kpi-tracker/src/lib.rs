mod commons;
mod db;
mod db_schema;
mod subgraph;
mod tasks;
mod utils;

use std::sync::Arc;
use std::{env, fs::File, path::PathBuf};

use db::Db;
use futures::stream::FuturesUnordered;
use futures::{stream::StreamExt, FutureExt};
use metrom_commons::clients::defillama::DefiLlamaClient;
use metrom_commons::cron_scheduler::CronScheduler;
use subgraph::AmmSubgraphClient;
use tasks::{UpdateTokensAndPoolsParams, UpdateTvlMeasurementsParams};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{EnvFilter, FmtSubscriber};

use crate::commons::Config;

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

    let file =
        File::open(path).unwrap_or_else(|_| panic!("Could not open config file at path {path}"));

    serde_yaml::from_reader(file)
        .unwrap_or_else(|_| panic!("Could not deserialize config file at path {path}"))
}

pub async fn start() {
    setup_tracing();

    let config = get_config().await;

    let db = Db::connect(&config.db)
        .await
        .expect("Could not get database connection pool");

    let defillama_client = DefiLlamaClient::new().expect("Could not build DefiLlama client");

    let mut amm_subgraph_clients = vec![];
    for (amm, url) in config.amm_subgraphs.into_iter() {
        amm_subgraph_clients.push(
            AmmSubgraphClient::new(amm.clone(), url.clone()).unwrap_or_else(|_| {
                panic!("Could not build AMM subgraph client for AMM {amm} with URL {url}")
            }),
        );
    }
    let amm_subgraph_clients = Arc::new(amm_subgraph_clients);

    let update_tokens_and_pools_task = CronScheduler::start(
        config.tokens_and_pools_schedule,
        UpdateTokensAndPoolsParams {
            db: db.clone(),
            amm_subgraph_clients: amm_subgraph_clients.clone(),
        },
        move |execution_time, params| {
            async move {
                if let Err(err) =
                    tasks::update_tokens_and_pools(execution_time.naive_utc(), params).await
                {
                    tracing::error!("An error occurred while updating tokens and pools: {err:?}")
                }
            }
            .boxed()
        },
    )
    .expect("Could not start TVL measurements update task");

    let update_tvl_measurements_task = CronScheduler::start(
        config.tvl_measurements_schedule,
        UpdateTvlMeasurementsParams {
            db: db.clone(),
            base_tokens: config.base_tokens,
            amm_subgraph_clients,
            defillama_client,
        },
        move |execution_time, params| {
            async move {
                if let Err(err) =
                    tasks::update_tvl_measurements(execution_time.naive_utc(), params).await
                {
                    tracing::error!("An error occurred while updating TVL measurements: {err:?}")
                }
            }
            .boxed()
        },
    )
    .expect("Could not start TVL measurements update task");

    let mut tasks = FuturesUnordered::new();

    tasks.push(update_tokens_and_pools_task);
    tasks.push(update_tvl_measurements_task);

    while tasks.next().await.is_some() {
        tracing::error!("A task unexpectedly stopped, address immediately");
    }
}
