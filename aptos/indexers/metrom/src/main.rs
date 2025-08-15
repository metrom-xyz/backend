use std::{sync::Arc, time::Duration};

use anyhow::Result;
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::TransactionStreamConfig,
    builder::ProcessorBuilder,
    common_steps::{
        DEFAULT_UPDATE_PROCESSOR_STATUS_SECS, TransactionStreamStep, VersionTrackerStep,
    },
    postgres::{
        SDK_MIGRATIONS,
        utils::{
            checkpoint::{
                PostgresChainIdChecker, PostgresProcessorStatusSaver, get_starting_version,
            },
            database::{ArcDbPool, new_db_pool, run_migrations},
        },
    },
    server_framework::register_probes_and_metrics_handler,
    traits::IntoRunnableStep,
    utils::chain_id_check::check_or_update_chain_id,
};
use diesel_migrations::{EmbeddedMigrations, embed_migrations};
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_chain_adapter_client::ChainAdapterClient;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{db::Db, indexer::MetromIndexer, types::Config};

mod db;
mod events;
mod indexer;
mod types;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!("./db/migrations");

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(10);
const BASE_PROCESSOR_NAME: &str = "metrom-indexer";
const CHANNEL_SIZE: usize = 10;

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let pool_size = (config.db.pool_size / 2).max(1);

    // we run migrations and do everything we need to do with Diesel here, then later we use Tokio Postgres
    let diesel_connection_string =
        if let Some(ref ca_certificate_path) = config.db.ca_certificate_path {
            format!(
                "{}&sslrootcert={}",
                config.db.connection_string.clone(),
                ca_certificate_path
            )
        } else {
            config.db.connection_string.clone()
        };
    let diesel_pool = new_db_pool(&diesel_connection_string, Some(pool_size as u32))
        .await
        .expect("Failed to create connection pool");

    run_migrations(
        diesel_connection_string.clone(),
        diesel_pool.clone(),
        MIGRATIONS,
    )
    .await;

    run_migrations(
        diesel_connection_string.clone(),
        diesel_pool.clone(),
        SDK_MIGRATIONS,
    )
    .await;

    let db = Db::connect(
        config.db.connection_string.clone(),
        config.db.ca_certificate_path,
        pool_size,
    )
    .await
    .expect("Could not connect to the database");

    let mut indexer_tasks = FuturesUnordered::new();

    for (chain_name, indexer_config) in config.indexers {
        indexer_tasks.push(
            start_indexer(
                db.clone(),
                diesel_pool.clone(),
                config.chain_adapter_url.clone(),
                config.health_check_port,
                chain_name.clone(),
                indexer_config,
            )
            .instrument(error_span!("indexer", chain = chain_name)),
        );
    }

    while let Some(result) = indexer_tasks.next().in_current_span().await {
        if let Err(err) = result {
            tracing::error!("An indexing task stopped, address immediately: {err:?}");
        } else {
            tracing::error!("An indexing task stopped, address immediately");
        }
    }

    Ok(())
}

async fn start_indexer(
    db: Db,
    diesel_pool: ArcDbPool,
    chain_adapter_url: String,
    health_check_port: u16,
    chain_name: String,
    indexer_config: TransactionStreamConfig,
) -> anyhow::Result<()> {
    let chain_id = check_or_update_chain_id(
        &indexer_config,
        &PostgresChainIdChecker::new(diesel_pool.clone()),
    )
    .in_current_span()
    .await
    .unwrap_or_else(|err| {
        panic!("Failed to check or update chain id for chain {chain_name}: {err:?}")
    });

    let chain_adapter_client = ChainAdapterClient::new(
        chain_id as i32,
        chain_adapter_url,
        CHAIN_ADAPTER_TIMEOUT,
    )
    .map(Arc::new)
    .unwrap_or_else(|err| {
        panic!("Could not instantiate chain adapter client for chain with id {chain_id}: {err:?}")
    });

    let processor_name = &format!("{BASE_PROCESSOR_NAME}-{chain_name}");

    let starting_version = get_starting_version(
        processor_name,
        indexer_config.clone(),
        diesel_pool.clone(),
    )
    .in_current_span()
    .await
    .unwrap_or_else(|err| {
        panic!("Failed to get starting version from the database for chain {chain_name}: {err:?}")
    });

    let transaction_stream_step = TransactionStreamStep::new(TransactionStreamConfig {
        starting_version: Some(starting_version),
        ..indexer_config
    })
    .in_current_span()
    .await
    .unwrap_or_else(|err| {
        panic!("Failed to initialize transaction stream step for chain {chain_name}: {err:?}")
    });

    let version_tracker_step = VersionTrackerStep::new(
        PostgresProcessorStatusSaver::new(processor_name, diesel_pool.clone()),
        DEFAULT_UPDATE_PROCESSOR_STATUS_SECS,
    );

    let mut tasks = JoinSet::new();

    tasks.spawn(async move {
        register_probes_and_metrics_handler(health_check_port, vec![])
            .in_current_span()
            .await;
        Ok::<(), anyhow::Error>(())
    });

    tasks.spawn(async move {
        let (_, buffer_receiver) = ProcessorBuilder::new_with_inputless_first_step(
            transaction_stream_step.into_runnable_step(),
        )
        .connect_to(
            MetromIndexer::new(chain_id as i32, db, chain_adapter_client).into_runnable_step(),
            CHANNEL_SIZE,
        )
        .connect_to(version_tracker_step.into_runnable_step(), CHANNEL_SIZE)
        .end_and_return_output_receiver(CHANNEL_SIZE);

        loop {
            match buffer_receiver.recv().in_current_span().await {
                Ok(_) => {}
                Err(err) => {
                    tracing::error!("Channel has closed: {err:?}");
                    return Ok(());
                }
            }
        }
    });

    while let Some(res) = tasks.join_next().in_current_span().await {
        tracing::error!(
            "Either the healthcheck or indexing tasks stopped, address immediately: {res:?}"
        );
    }

    Ok(())
}
