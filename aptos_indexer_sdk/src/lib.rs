use std::time::Instant;

use anyhow::Context;
use chrono::DateTime;

use crate::{
    events_source::EventsSource,
    node_api_client::NodeApiClient,
    traits::{AptosIndexerDb, AptosProcessor, BatchAptosIndexerDb, Checkpoint},
    types::IndexerConfig,
};

pub mod cache;
pub mod events_source;
pub mod node_api_client;
pub mod traits;
pub mod types;
pub mod utils;

pub async fn index<D, P>(
    db: D,
    chain_id: i32,
    config: IndexerConfig,
    mut processor: P,
) -> anyhow::Result<()>
where
    D: AptosIndexerDb,
    P: AptosProcessor<D::BatchDb> + Send + Sync + 'static,
{
    let node_api_client =
        NodeApiClient::new(config.node_api_url.clone(), config.base.auth_token.clone())
            .context("Could not instantiate the Aptos node API client")?;

    let db_starting_version = db
        .get_latest_indexed_version(chain_id)
        .await
        .with_context(|| {
            format!("Failed to get starting version from the database for chain {chain_id}")
        })?;

    let mut events_source = EventsSource::new(
        chain_id,
        config.events_cache,
        db_starting_version,
        config.base,
    )
    .await
    .with_context(|| format!("Could not initialize events source for chain with id {chain_id}"))?;

    loop {
        let instant = Instant::now();

        let batch = events_source.get_next_batch().await.with_context(|| {
            format!("Could not get next transactions batch in chain with id {chain_id}")
        })?;

        let mut batch_db = db
            .begin_indexing_batch()
            .await
            .with_context(|| format!("Could not begin indexing batch"))?;

        processor
            .process(&mut batch_db, batch.processable_transactions)
            .await
            .context("Could not process transactions batch")?;

        let last_tx_timestamp = node_api_client
            .fetch_timestamp_at_version(batch.to_version)
            .await
            .with_context(|| {
                format!(
                    "Could not fetch timestamp for transaction at version {}",
                    batch.to_version
                )
            })?;
        let last_tx_version = batch.to_version;

        let stale_data_cutoff =
            if let Some(stale_data_cutoff_seconds) = config.stale_data_cutoff_seconds {
                let stale_data_cutoff =
                    last_tx_timestamp.and_utc().timestamp() - stale_data_cutoff_seconds as i64;
                Some(
                    DateTime::from_timestamp(stale_data_cutoff, 0)
                        .with_context(|| {
                            format!("Could not convert stale data cutoff timestamp to DateTime")
                        })?
                        .naive_utc(),
                )
            } else {
                None
            };

        let deleted_stale_rows = batch_db
            .commit_indexing_batch(
                chain_id,
                Checkpoint {
                    timestamp: last_tx_timestamp,
                    version: last_tx_version,
                },
                stale_data_cutoff,
            )
            .await
            .with_context(|| format!("Could not update checkpoint for chain with id {chain_id}"))?;

        tracing::info!(
            "Deleted {deleted_stale_rows} stale rows and persisted checkpoint with tx version {last_tx_version} at date {last_tx_timestamp} (taken {}ms)",
            (Instant::now() - instant).as_millis()
        );
    }
}
