use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::{TransactionStream, TransactionStreamConfig},
    builder::ProcessorBuilder,
    common_steps::{
        DEFAULT_UPDATE_PROCESSOR_STATUS_SECS, TransactionStreamStep, VersionTrackerStep,
    },
    server_framework::register_probes_and_metrics_handler,
    traits::IntoRunnableStep,
};
use metrom_chain_adapter_client::ChainAdapterClient;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{
    db::Db,
    steps::{checkpoint_saver::CheckpointSaver, indexer::MetromIndexer},
    types::Config,
};

mod db;
mod events;
mod steps;
mod types;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(10);
const CHANNEL_SIZE: usize = 10;

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(
        config.db.connection_string.clone(),
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .expect("Could not connect to the database");

    let mut indexer_tasks = JoinSet::new();

    for (chain_name, indexer_config) in config.indexers {
        indexer_tasks.spawn(
            start_indexer(
                db.clone(),
                config.chain_adapter_url.clone(),
                config.health_check_port,
                chain_name.clone(),
                indexer_config,
            )
            .instrument(error_span!("indexer", chain = chain_name)),
        );
    }

    while let Some(res) = indexer_tasks.join_next().in_current_span().await {
        tracing::error!("An indexing task stopped, address immediately: {res:?}");
    }

    Ok(())
}

async fn start_indexer(
    db: Db,
    chain_adapter_url: String,
    health_check_port: u16,
    chain_name: String,
    indexer_config: TransactionStreamConfig,
) -> anyhow::Result<()> {
    let chain_id = TransactionStream::new(indexer_config.clone())
        .await
        .context("Could not initialize transaction stream")?
        .get_chain_id()
        .in_current_span()
        .await
        .map(|chain_id| chain_id as i32)
        .with_context(|| format!("Failed to fetch chain id for chain {chain_name}"))?;

    let chain_adapter_client =
        ChainAdapterClient::new(chain_id as i32, chain_adapter_url, CHAIN_ADAPTER_TIMEOUT)
            .map(Arc::new)
            .with_context(|| {
                format!("Could not instantiate chain adapter client for chain with id {chain_id}")
            })?;

    let db_starting_version = db
        .get_latest_indexed_version(chain_id)
        .in_current_span()
        .await
        .with_context(|| {
            format!("Failed to get starting version from the database for chain {chain_name}")
        })?;

    let transaction_stream_step = TransactionStreamStep::new(TransactionStreamConfig {
        starting_version: db_starting_version.or(indexer_config.starting_version),
        ..indexer_config
    })
    .in_current_span()
    .await
    .with_context(|| {
        format!("Failed to initialize transaction stream step for chain {chain_name}")
    })?;

    let version_tracker_step = VersionTrackerStep::new(
        CheckpointSaver::new(chain_id, db.clone()),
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
