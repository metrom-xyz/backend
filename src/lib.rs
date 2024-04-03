pub mod commons;
pub mod db;
pub mod s3_client;
pub mod subgraph;
pub mod watcher;

use std::{env, path::PathBuf, process::exit, sync::Arc};

use carrot_commons::config::get_config;
use cron::Schedule;
use diesel::Connection;
use diesel_async::{async_connection_wrapper::AsyncConnectionWrapper, AsyncPgConnection};
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use num_bigint::BigUint as NumBigUint;
use num_traits::FromPrimitive;
use subgraph::amm_client::AmmSubgraphClient;
use tokio::task::JoinSet;
use tracing_subscriber::{filter::LevelFilter, EnvFilter, FmtSubscriber};

use crate::{
    commons::Config,
    db::BigUint,
    s3_client::S3Client,
    subgraph::{blocks_client::BlocksSubgraphClient, metrom_client::MetromSubgraphClient},
    watcher::watch,
};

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
        .with_target(false)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(true)
        .finish();
    if let Err(err) = tracing::subscriber::set_global_default(subscriber) {
        tracing::error!(error = ?err, "Error while setting up tracing");
        exit(1);
    }

    tracing::debug!("Reading config");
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
            tracing::error!(error = ?err, "Could not read config");
            exit(1);
        }
    };

    tracing::debug!("Setting up S3 bucket client");
    let s3_client = match S3Client::new(config.environment, config.s3).await {
        Ok(client) => Arc::new(client),
        Err(err) => {
            tracing::error!(error = ?err,"Could not determine S3 region");
            exit(1);
        }
    };

    tracing::debug!("Connecting to database");
    let db_connection_pool = match db::connect(&config.db_connection_string).await {
        Ok(db_connection_pool) => db_connection_pool,
        Err(err) => {
            tracing::error!(error = ?err, "Could not connect to the database");
            exit(1);
        }
    };

    if let Err(err) = tokio::task::spawn_blocking(move || {
        tracing::debug!("Getting wrapped, migration-running, database connection");
        let mut async_wrapper: AsyncConnectionWrapper<AsyncPgConnection> =
            match AsyncConnectionWrapper::establish(&config.db_connection_string) {
                Ok(res) => res,
                Err(err) => {
                    tracing::error!(error = ?err, "Could not get wrapped database connection necessary to run any pending migrations");
                    exit(1);
                }
            };

        tracing::debug!("Running pending migrations");
        async_wrapper.run_pending_migrations(MIGRATIONS).unwrap();
    })
    .await
    {
        tracing::error!(error = ?err, "Could not execute pending migrations");
        exit(1);
    }

    let mut join_set = JoinSet::new();
    for (chain_id, chain_config) in config.chain_configs.into_iter() {
        tracing::debug!(chain_id, "Setting up chain watcher");

        let chain_id = match NumBigUint::from_u32(chain_id) {
            Some(res) => res,
            None => {
                tracing::error!(
                    "Could not convert chain id {} to a big unsigned integer",
                    chain_id
                );
                exit(1)
            }
        };
        let chain_id = BigUint(chain_id);

        let blocks_subgraph_client =
            match BlocksSubgraphClient::new(chain_config.subgraphs.blocks.clone()) {
                Ok(res) => Arc::new(res),
                Err(err) => {
                    tracing::error!(
                        chain_id = %chain_id,
                        url = chain_config.subgraphs.blocks,
                        error = ?err,
                        "Failed to create blocks subgraph client",
                    );
                    exit(1);
                }
            };

        let metrom_subgraph_client = match MetromSubgraphClient::new(
            chain_id.clone(),
            chain_config.subgraphs.metrom.clone(),
        ) {
            Ok(res) => Arc::new(res),
            Err(err) => {
                tracing::error!(
                    chain_id = %chain_id,
                    url = chain_config.subgraphs.blocks,
                    error = ?err,
                    "Failed to create Metrom subgraph client",
                );
                exit(1);
            }
        };

        let amm_subgraph_clients = chain_config.subgraphs.amms.into_iter().fold(
            vec![],
            |mut clients, (amm, subgraph_url)| {
                let client = match AmmSubgraphClient::new(
                    chain_id.clone(),
                    amm.clone(),
                    subgraph_url.clone(),
                ) {
                    Ok(res) => Arc::new(res),
                    Err(err) => {
                        tracing::error!(
                            amm,
                            chain_id = %chain_id,
                            url = subgraph_url,
                            error = ?err,
                            "Failed to create AMM subgraph client",
                        );
                        exit(1);
                    }
                };
                clients.push(client);
                clients
            },
        );

        let update_schedule = match chain_config.update_schedule.parse::<Schedule>() {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    expression = chain_config.update_schedule,
                    error = ?err,
                    "Could not parse update schedule cron expression"
                );
                exit(1);
            }
        };

        let epoch_schedule = match chain_config.epoch_schedule.parse::<Schedule>() {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    expression = chain_config.update_schedule,
                    error = ?err,
                    "Could not parse epoch schedule cron expression"
                );
                exit(1);
            }
        };

        let reorg_offset = match NumBigUint::from_u32(chain_config.reorg_offset) {
            Some(res) => res,
            None => {
                tracing::error!(
                    chain_id = %chain_id,
                    "Could not convert reorg offset to a big unsigned integer",
                );
                exit(1)
            }
        };
        let reorg_offset = BigUint(reorg_offset);

        join_set.spawn(watch(
            db_connection_pool.clone(),
            s3_client.clone(),
            chain_id,
            update_schedule,
            epoch_schedule,
            reorg_offset,
            blocks_subgraph_client,
            metrom_subgraph_client,
            Arc::new(amm_subgraph_clients),
        ));
    }

    // wait forever unless some task stops with an error
    while let Some(join_result) = join_set.join_next().await {
        if let Err(err) = join_result {
            tracing::error!(
                error = ?err,
                "A chain handling task unexpectedly stopped with an error",
            );
            exit(1);
        }
    }
}
