use anyhow::Result;
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::TransactionStreamConfig,
    builder::ProcessorBuilder,
    common_steps::{
        DEFAULT_UPDATE_PROCESSOR_STATUS_SECS, TransactionStreamStep, VersionTrackerStep,
    },
    postgres::{
        SDK_MIGRATIONS,
        basic_processor::basic_processor_function::ProcessConfig,
        utils::{
            checkpoint::{
                PostgresChainIdChecker, PostgresProcessorStatusSaver, get_starting_version,
            },
            database::{new_db_pool, run_migrations},
        },
    },
    server_framework::{GenericConfig, register_probes_and_metrics_handler},
    traits::IntoRunnableStep,
    utils::chain_id_check::check_or_update_chain_id,
};
use diesel_migrations::{EmbeddedMigrations, embed_migrations};
use serde::Deserialize;

use crate::{db::Db, indexer::MetromIndexer};

mod db;
mod events;
mod indexer;
mod types;

const MIGRATIONS: EmbeddedMigrations = embed_migrations!("./db/migrations");

const PROCESSOR_NAME: &str = "metrom-indexer";

#[derive(Deserialize)]
pub struct Config {
    chain_adapter_url: String,
    processor: GenericConfig<ProcessConfig>,
}

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    // we run migrations and do everything we need to do with Diesel here, then later we use Tokio Postgres
    let (chain_id, transaction_stream_step, version_tracker_step) = {
        let diesel_pool = new_db_pool(
            &config
                .processor
                .server_config
                .postgres_config
                .connection_string,
            Some(config.processor.server_config.postgres_config.db_pool_size),
        )
        .await
        .expect("Failed to create connection pool");

        run_migrations(
            config
                .processor
                .server_config
                .postgres_config
                .connection_string
                .clone(),
            diesel_pool.clone(),
            MIGRATIONS,
        )
        .await;

        run_migrations(
            config
                .processor
                .server_config
                .postgres_config
                .connection_string
                .clone(),
            diesel_pool.clone(),
            SDK_MIGRATIONS,
        )
        .await;

        let chain_id = check_or_update_chain_id(
            &config.processor.server_config.transaction_stream_config,
            &PostgresChainIdChecker::new(diesel_pool.clone()),
        )
        .await
        .expect("Failed to check or update chain id");

        let starting_version = get_starting_version(
            PROCESSOR_NAME,
            config
                .processor
                .server_config
                .transaction_stream_config
                .clone(),
            diesel_pool.clone(),
        )
        .await
        .expect("Failed to get starting version from the database");

        let transaction_stream_step = TransactionStreamStep::new(TransactionStreamConfig {
            starting_version: Some(starting_version),
            ..config.processor.server_config.transaction_stream_config
        })
        .await
        .expect("Failed to initialize transaction stream step");

        let version_tracker_step = VersionTrackerStep::new(
            PostgresProcessorStatusSaver::new(PROCESSOR_NAME, diesel_pool.clone()),
            DEFAULT_UPDATE_PROCESSOR_STATUS_SECS,
        );

        (chain_id, transaction_stream_step, version_tracker_step)
    };

    let db = Db::connect(
        chain_id,
        config.chain_adapter_url,
        config
            .processor
            .server_config
            .postgres_config
            .connection_string
            .clone(),
        None,
        3,
    )
    .await
    .expect("Could not connect to the database");

    // Connect processor steps together
    let (_, buffer_receiver) = ProcessorBuilder::new_with_inputless_first_step(
        transaction_stream_step.into_runnable_step(),
    )
    .connect_to(MetromIndexer::new(db).into_runnable_step(), 10)
    .connect_to(version_tracker_step.into_runnable_step(), 10)
    .end_and_return_output_receiver(10);

    tokio::try_join! {
        async move {
            register_probes_and_metrics_handler(config.processor.health_check_port, config.processor.metrics_config.additional_labels.clone()).await;
            anyhow::Ok(())
        },
        async move {
            loop {
                match buffer_receiver.recv().await {
                    Ok(_) => {}
                    Err(_) => {
                        tracing::info!("Channel is closed");
                        return anyhow::Ok(());
                    }
                }
            }
        },
    }.expect("A task stopped, address immediately");

    Ok(())
}
