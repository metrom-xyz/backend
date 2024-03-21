pub mod chain_handler;
pub mod commons;
pub mod db;
pub mod subgraph;

use std::{env, path::PathBuf, process::exit, sync::Arc};

use carrot_commons::config::get_config;
use diesel::Connection;
use tokio::task::JoinSet;
use tracing::info_span;
use tracing_futures::Instrument;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};

use crate::{
    chain_handler::handle_chain,
    commons::Config,
    subgraph::{blocks_client::BlocksSubgraphClient, metrom_client::MetromSubgraphClient},
};
use diesel_async::{async_connection_wrapper::AsyncConnectionWrapper, pg::AsyncPgConnection};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("./migrations");

pub async fn main() {
    let tracing_env_filter = match EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
    {
        Ok(res) => res,
        Err(err) => {
            println!("Could not get tracing level from env: {:?}", err);
            exit(1);
        }
    };

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();
    if let Err(err) = tracing::subscriber::set_global_default(subscriber) {
        tracing::error!("Error while setting up tracing: {:?}", err);
        exit(1);
    }

    let alt_config_path = if let Some(alt_config_path) = env::var("CONFIG_PATH").ok() {
        let mut path = PathBuf::new();
        path.push(alt_config_path);
        Some(path)
    } else {
        None
    };
    let config: Config = match get_config("metrom-backend", alt_config_path) {
        Ok(config) => config,
        Err(err) => {
            tracing::error!("Could not read config: {:?}", err);
            exit(1);
        }
    };

    let db_connection_pool = match db::connect(&config.db_connection_string).await {
        Ok(db_connection_pool) => db_connection_pool,
        Err(err) => {
            tracing::error!("Could not connect to the database: {:?}", err);
            exit(1);
        }
    };

    if let Err(err) = tokio::task::spawn_blocking(move || {
        let mut async_wrapper: AsyncConnectionWrapper<AsyncPgConnection> =
            match AsyncConnectionWrapper::establish(&config.db_connection_string) {
                Ok(res) => res,
                Err(err) => {
                    tracing::error!(
                        "Could not get migration-runnable connection to the database: {:?}",
                        err
                    );
                    exit(1);
                }
            };

        async_wrapper.run_pending_migrations(MIGRATIONS).unwrap();
    })
    .await
    {
        tracing::error!("Could not run pending migrations: {:?}", err);
        exit(1);
    };

    let mut join_set = JoinSet::new();
    for (chain_id, chain_config) in config.chain_configs.into_iter() {
        let blocks_subgraph_client =
            match BlocksSubgraphClient::new(chain_config.subgraphs.blocks.clone()) {
                Ok(res) => Arc::new(res),
                Err(err) => {
                    tracing::error!(
                        "Failed to create blocks subgraph client for chain id {} with URL {}: {:?}",
                        chain_id,
                        chain_config.subgraphs.blocks,
                        err,
                    );
                    exit(1);
                }
            };

        let metrom_subgraph_client =
            match MetromSubgraphClient::new(chain_id, chain_config.subgraphs.metrom.clone()) {
                Ok(res) => Arc::new(res),
                Err(err) => {
                    tracing::error!(
                        "Failed to create Metrom subgraph client for chain id {} with URL {}: {:?}",
                        chain_id,
                        chain_config.subgraphs.blocks,
                        err,
                    );
                    exit(1);
                }
            };

        join_set.spawn(
            handle_chain(
                db_connection_pool.clone(),
                chain_id,
                chain_config.update_interval_seconds,
                chain_config.reorg_offset,
                blocks_subgraph_client,
                metrom_subgraph_client,
            )
            .instrument(info_span!("chain-handler", chain_id)),
        );
    }

    // wait forever unless some task stops with an error
    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Ok(result) => {
                if let Err(error) = result {
                    tracing::error!("A task unexpectedly stopped with an error: {:?}", error);
                    exit(1);
                }
            }
            Err(error) => {
                tracing::error!("An error occurred in a running task: {:?}", error);
                exit(1);
            }
        }
    }
}
