mod commons;
mod db;
mod db_schema;
mod routes;
mod subgraph;
mod tasks;

use std::collections::HashMap;
use std::{env, fs::File, path::PathBuf};

use commons::BaseTokens;
use db::Db;
use futures::stream::FuturesUnordered;
use futures::{stream::StreamExt, FutureExt};
use metrom_commons::clients::defillama::DefiLlamaClient;
use metrom_commons::cron_scheduler::CronScheduler;
use metrom_commons::types::BigUint;
use subgraph::AmmSubgraphClient;
use tasks::{serve_api, UpdateTvlMeasurementsParams};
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

    let base_tokens = config
        .chains
        .clone()
        .into_iter()
        .map(|chain| (chain.id, chain.base_tokens))
        .collect::<HashMap<BigUint, BaseTokens>>();

    let mut amm_subgraph_clients = vec![];
    for chain in config.chains.into_iter() {
        for url in chain.amm_subgraphs.into_iter() {
            amm_subgraph_clients.push(
                AmmSubgraphClient::new(url.clone(), chain.id.clone()).unwrap_or_else(|_| {
                    panic!("Could not build AMM subgraph client for with URL {url}")
                }),
            );
        }
    }

    let update_tvl_measurements_tasks = CronScheduler::start(
        config.measurements_schedule,
        UpdateTvlMeasurementsParams {
            db: db.clone(),
            base_tokens,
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

    tasks.push(
        async {
            match update_tvl_measurements_tasks.await {
                Ok(res) => {
                    match res {
                        Ok(_) => {
                            tracing::error!("The TVL measurements update task stopped without errors, address immediately");
                        },
                        Err(err) => {
                            tracing::error!("The TVL measurements update task stopped with an error, address immediately: {err:?}");
                        }
                    }
                },
                Err(err) => {
                    tracing::error!("The TVL measurements update task stopped, address immediately: {err:?}");
                }
            }
        }
        .boxed(),
    );

    tasks.push(serve_api(config.api, db.clone()).boxed());

    while tasks.next().await.is_some() {
        tracing::error!("A task unexpectedly stopped, address immediately");
    }
}
