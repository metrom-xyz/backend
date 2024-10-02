mod commons;
pub mod db;
pub mod subgraph;
mod tasks;

use std::sync::Arc;
use std::{env, fs::File, path::PathBuf};

use alloy::providers::ProviderBuilder;
use db::Db;
use futures::FutureExt;
use metrom_commons::clients::defillama::DefiLlamaClient;
use metrom_commons::clients::get_retryable_http_rpc_client;
use metrom_commons::cron_scheduler::CronScheduler;
use subgraph::AmmSubgraphClient;
use tasks::UpdateParams;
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
        .unwrap_or_else(|err| panic!("Could not deserialize config file at path {path}: {err:?}"))
}

pub async fn start() {
    setup_tracing();

    let config = get_config().await;

    let db = Db::connect(&config.db)
        .await
        .expect("Could not get database connection pool");

    let defillama_client = DefiLlamaClient::new().expect("Could not build DefiLlama client");

    let rpc_client = get_retryable_http_rpc_client(config.rpc_url)
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let rpc_provider = Arc::new(ProviderBuilder::new().on_client(rpc_client));

    let mut amm_subgraph_clients = vec![];
    for (slug, config) in config.amms.into_iter() {
        amm_subgraph_clients.push(
            AmmSubgraphClient::new(slug.clone(), config.subgraph_url.clone(), config.fee_unit)
                .unwrap_or_else(|err| {
                    panic!(
                        "Could not build AMM subgraph client for AMM {} with URL {}: {:?}",
                        slug, config.subgraph_url, err
                    )
                }),
        );
    }
    let amm_subgraph_clients = Arc::new(amm_subgraph_clients);

    let result = CronScheduler::start(
        config.update_schedule,
        UpdateParams {
            chain_id: config.chain_id.clone(),
            db,
            rpc_provider,
            min_base_token_liquidity_usd: config.min_base_token_liquidity_usd,
            max_measurements_range_seconds: config.max_measurements_range_seconds as i32,
            base_tokens: Arc::new(config.base_tokens),
            amm_subgraph_clients: amm_subgraph_clients.clone(),
            defillama_client,
        },
        move |_, params| {
            async move {
                if let Err(err) = tasks::update(params).await {
                    tracing::error!("An error occurred while running the update task: {err:?}")
                }
            }
            .boxed()
        },
    )
    .expect("Could not start update task")
    .await;

    if let Err(err) = result {
        tracing::error!("The update task errored out, address immediately: {err:?}");
    } else {
        tracing::error!("The update task unexpectedly stopped, address immediately");
    }
}
