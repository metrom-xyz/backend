use std::time::Instant;

use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, Utc};
use tokio::sync::mpsc::{self, Receiver, Sender};

use crate::{
    events_source::{EventsBatch, EventsSource},
    node_api_client::NodeApiClient,
    traits::{AptosIndexerDb, AptosProcessor, BatchAptosIndexerDb},
    types::{IndexerConfig, StaleDataConfig},
};

pub mod cache;
pub mod events_source;
pub mod node_api_client;
pub mod traits;
pub mod types;
pub mod utils;

pub use aptos_indexer_processor_sdk;

const DEFAULT_PREFETCH_SIZE: usize = 2;

pub struct Indexer<D, P>
where
    D: AptosIndexerDb,
    P: AptosProcessor<D::BatchDb> + Send + Sync + 'static,
{
    db: D,
    chain_id: i32,
    events_source: EventsSource,
    node_api_client: NodeApiClient,
    processor: P,
    tx: Sender<EventsBatch>,
    rx: Receiver<EventsBatch>,
    stale_data_config: Option<StaleDataConfig>,
    last_deleted_stale_data: NaiveDateTime,
}

impl<D, P> Indexer<D, P>
where
    D: AptosIndexerDb,
    P: AptosProcessor<D::BatchDb> + Send + Sync + 'static,
{
    pub async fn new(
        db: D,
        chain_id: i32,
        config: IndexerConfig,
        processor: P,
    ) -> anyhow::Result<Self> {
        let node_api_client =
            NodeApiClient::new(config.node_api_url.clone(), config.base.auth_token.clone())
                .context("Could not instantiate the Aptos node API client")?;

        let db_starting_version = db.get_latest_indexed_version(chain_id).await.with_context(
            || format!("Failed to get starting version from the database for chain {chain_id}",),
        )?;

        let events_source = EventsSource::new(
            chain_id,
            config.events_cache,
            db_starting_version,
            config.base,
        )
        .await
        .with_context(|| {
            format!("Could not initialize events source for chain with id {chain_id}")
        })?;

        let (tx, rx) =
            mpsc::channel::<EventsBatch>(config.prefetch_size.unwrap_or(DEFAULT_PREFETCH_SIZE));

        Ok(Self {
            db,
            chain_id,
            events_source,
            node_api_client,
            processor,
            tx,
            rx,
            stale_data_config: config.stale_data,
            last_deleted_stale_data: DateTime::UNIX_EPOCH.naive_utc(),
        })
    }

    pub async fn index(mut self) -> anyhow::Result<()> {
        let fetcher = tokio::spawn(async move {
            loop {
                let batch = self.events_source.get_next_batch().await?;
                if let Err(err) = self.tx.send(batch).await.with_context(|| {
                    format!(
                        "Could not send next batch to channel receiver in chain with id {}",
                        self.chain_id
                    )
                }) {
                    return Err(err);
                }
            }
        });

        while let Some(batch) = self.rx.recv().await {
            let instant = Instant::now();

            let mut batch_db = self
                .db
                .begin_indexing_batch()
                .await
                .context("Could not begin indexing batch")?;

            self.processor
                .process(&mut batch_db, batch.processable_transactions)
                .await
                .context("Could not process transactions batch")?;

            let last_tx_timestamp = if let Some(to_timestamp) = batch.to_timestamp {
                to_timestamp
            } else {
                self.node_api_client
                    .fetch_timestamp_at_version(batch.to_version)
                    .await
                    .with_context(|| {
                        format!(
                            "Could not fetch timestamp for transaction at version {}",
                            batch.to_version
                        )
                    })?
            };
            let last_tx_version = batch.to_version;

            batch_db
                .update_checkpointing(self.chain_id, last_tx_version, last_tx_timestamp)
                .await
                .with_context(|| {
                    format!(
                        "Could not update checkpoint for chain with id {}",
                        self.chain_id
                    )
                })?;

            let now = Utc::now().naive_utc();
            let deleted_stale_rows = if let Some(ref stale_data_config) = self.stale_data_config
                && (now - self.last_deleted_stale_data).num_seconds()
                    >= stale_data_config.run_every_seconds as i64
            {
                let stale_data_cutoff = last_tx_timestamp.and_utc().timestamp()
                    - stale_data_config.cutoff_seconds as i64;

                let stale_data_cutoff = DateTime::from_timestamp(stale_data_cutoff, 0)
                    .context("Could not convert stale data cutoff timestamp to DateTime")?
                    .naive_utc();

                let deleted_stale_rows = batch_db
                    .delete_stale_data(self.chain_id, stale_data_cutoff)
                    .await
                    .with_context(|| {
                        format!(
                            "Could not delete stale data checkpoint for chain with id {}",
                            self.chain_id
                        )
                    })?;

                self.last_deleted_stale_data = now;

                deleted_stale_rows
            } else {
                0
            };

            batch_db.commit().await.with_context(|| {
                format!(
                    "Could not commit batch data for chain with id {}",
                    self.chain_id
                )
            })?;

            let millis_taken = (Instant::now() - instant).as_millis();
            if deleted_stale_rows > 0 {
                tracing::info!(
                    "Deleted {deleted_stale_rows} stale rows and checkpoint persisted with tx version {last_tx_version} at date {last_tx_timestamp} (processing took {millis_taken}ms)",
                );
            } else {
                tracing::info!(
                    "Checkpoint persisted with tx version {last_tx_version} at date {last_tx_timestamp} (processing took {millis_taken}ms)",
                );
            }
        }

        fetcher
            .await
            .context("The fetcher task stopped")?
            .context("The fetcher task stopped")?;

        Ok(())
    }
}
