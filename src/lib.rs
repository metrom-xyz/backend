pub mod api;
pub mod chain_handler;
pub mod commons;
pub mod db;
pub mod specification;
pub mod subgraph;

use std::{env, path::PathBuf, process::exit, sync::Arc, time::Duration};

use anyhow::Context;
use carrot_commons::config::get_config;
use tokio::task::JoinSet;
use tracing::info_span;
use tracing_futures::Instrument;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};

use crate::{
    chain_handler::handle_chain,
    commons::{ChainExecutionContext, Config},
    subgraph::blocks_client::BlocksSubgraphClient,
};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("./migrations");

fn setup_logging() -> anyhow::Result<()> {
    let subscriber = FmtSubscriber::builder()
        .json()
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()
                .context("could not get log level")?,
        )
        .with_ansi(true)
        .finish();
    tracing::subscriber::set_global_default(subscriber).context("tracing initialization failed")
}

pub async fn main() {
    if let Err(error) = setup_logging().context("could not initialize logging system") {
        tracing::error!("{:#}", error);
        exit(1);
    }

    let alt_config_path = if let Some(alt_config_path) = env::var("CONFIG_PATH").ok() {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        Some(path)
    } else {
        None
    };
    let config: Config =
        match get_config("metrom-backend", alt_config_path).context("could not read config") {
            Ok(config) => config,
            Err(error) => {
                tracing::error!("{:#}", error);
                exit(1);
            }
        };

    tracing::info!("connecting to database");
    let db_connection_pool = match db::connect(&config.db_connection_string) {
        Ok(db_connection_pool) => db_connection_pool,
        Err(error) => {
            tracing::error!("{:#}", error);
            exit(1);
        }
    };

    {
        let mut db_connection = match db_connection_pool
            .get()
            .context("could not get connection to database to run migrations")
        {
            Ok(db_connection) => db_connection,
            Err(error) => {
                tracing::error!("{:#}", error);
                exit(1);
            }
        };

        tracing::info!("running pending database migrations");
        db_connection.run_pending_migrations(MIGRATIONS).unwrap();
    }

    let mut join_set = JoinSet::new();

    for (chain_id, chain_config) in config.chain_configs.into_iter() {
        tracing::info!("setting up chain with id {chain_id}");

        let blocks_subgraph_client =
            match BlocksSubgraphClient::new(chain_config.subgraphs.blocks.clone()) {
                Ok(res) => Arc::new(res),
                Err(err) => {
                    tracing::error!(
                        "Failed to create blocks subgraph client for chain id {} with URL {}: {:#}",
                        chain_id,
                        err,
                        chain_config.subgraphs.blocks
                    );
                    exit(1);
                }
            };

        let chain_context = ChainExecutionContext {
            db_connection_pool: db_connection_pool.clone(),
            chain_id,
            update_interval: Duration::from_secs(chain_config.update_interval_seconds),
            epoch_interval_updates: chain_config.epoch_interval_updates,
            blocks_subgraph_client,
            reorg_offset: chain_config.reorg_offset,
        };

        join_set
            .spawn(handle_chain(chain_context).instrument(info_span!("chain-handler", chain_id)));
    }

    join_set.spawn(api::serve(config.api).instrument(info_span!("api-server")));

    // wait forever unless some task stops with an error
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Ok(result) => {
                if let Err(error) = result {
                    tracing::error!("a task unexpectedly stopped with an error: {:#}", error);
                    exit(1);
                }
            }
            Err(error) => {
                tracing::error!("an error happened in a running task: {:#}", error);
                exit(1);
            }
        }
    }
}
