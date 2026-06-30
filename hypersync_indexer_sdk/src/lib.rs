mod rpc_provider;
pub mod traits;
pub mod types;
pub mod utils;

use std::time::{Duration, Instant};

use alloy::{eips::BlockNumberOrTag, primitives::keccak256, providers::Provider};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, Utc};
use hypersync_client::{
    Decoder, SerializationFormat,
    format::FixedSizeData,
    net_types::{BlockField, LogField, LogFilter, Query},
};
use tokio::time::sleep;

use crate::{
    rpc_provider::{RpcProvider, get_chain_http_provider},
    traits::{
        Checkpoint, HyperSyncIndexerBatchDb, HyperSyncIndexerDb, HyperSyncProcessor,
        ProcessableEvent,
    },
    types::{IndexerConfig, IndexingSource, StaleDataConfig},
};

const HYPERSYNC_MAX_ATTEMPTS: usize = 5;
const HYPERSYNC_RETRY_BASE_DELAY: Duration = Duration::from_millis(250);

struct ProcessedIndexingStage {
    sources: Vec<IndexingSource>,
    event_topic_0s: Vec<FixedSizeData<32>>,
}

pub struct Indexer<D, P>
where
    D: HyperSyncIndexerDb,
    P: HyperSyncProcessor<D::BatchDb> + Send + Sync + 'static,
{
    db: D,
    chain_id: i32,
    rpc_provider: RpcProvider,
    hypersync_client: hypersync_client::Client,
    decoder: Decoder,
    stages: Vec<ProcessedIndexingStage>,
    from_block_number: u64,
    blocks_interval: u64,
    poll_interval: Duration,
    processor: P,
    stale_data_config: Option<StaleDataConfig>,
    last_deleted_stale_data: NaiveDateTime,
}

impl<D, P> Indexer<D, P>
where
    D: HyperSyncIndexerDb,
    P: HyperSyncProcessor<D::BatchDb> + Send + Sync + 'static,
{
    pub async fn new(
        db: D,
        chain_id: i32,
        hypersync_api_token: String,
        config: IndexerConfig,
        processor: P,
    ) -> anyhow::Result<Self> {
        let mut stages = vec![];
        let mut event_signatures = vec![];
        for stage in config.stages {
            let mut event_topic_0s: Vec<FixedSizeData<32>> = vec![];
            for signature in stage.event_signatures {
                let sanitized_signature = signature.replace("indexed", "").replace(" ", "");

                event_topic_0s.push(keccak256(sanitized_signature).0.into());
                event_signatures.push(signature);
            }

            stages.push(ProcessedIndexingStage {
                sources: stage.sources,
                event_topic_0s,
            });
        }

        let decoder = Decoder::from_signatures(&event_signatures)
            .context("Could not initialize events decoder with the provided signatures")?;

        let from_block_number = db
            .get_latest_indexed_block(chain_id)
            .await
            .context("Could not get latest indexed block from database")?
            .unwrap_or(config.start_block);

        let rpc_provider =
            get_chain_http_provider(chain_id, config.rpc_url).with_context(|| {
                format!(
                    "Could not instantiate RPC provider for chain with id {}",
                    chain_id
                )
            })?;

        let hypersync_client = hypersync_client::Client::builder()
            .chain_id(chain_id as u64)
            .api_token(hypersync_api_token)
            .serialization_format(SerializationFormat::CapnProto {
                should_cache_queries: false,
            })
            .build()
            .with_context(|| {
                format!("Could not build HyperSync client for chain with id {chain_id}")
            })?;

        Ok(Self {
            db,
            chain_id,
            rpc_provider,
            hypersync_client,
            stages,
            decoder,
            from_block_number,
            blocks_interval: config.blocks_interval,
            poll_interval: Duration::from_secs(config.poll_interval_seconds),
            processor,
            stale_data_config: config.stale_data,
            last_deleted_stale_data: DateTime::UNIX_EPOCH.naive_utc(),
        })
    }

    pub async fn index(mut self) -> anyhow::Result<()> {
        loop {
            let instant = Instant::now();

            let mut batch_db = self
                .db
                .begin_indexing_batch(self.chain_id)
                .await
                .context("Could not begin indexing batch")?;

            let to_block_number = self.from_block_number + self.blocks_interval;

            let mut tip_height = 0;
            let mut processed_events = 0;
            for stage in &self.stages {
                let mut addresses = vec![];
                for source in &stage.sources {
                    match source {
                        IndexingSource::Static { address } => {
                            addresses.push(*address);
                        }
                        IndexingSource::Dynamic => {
                            let dynamic_sources = self
                                .processor
                                .get_dynamic_filtered_addresses(&mut batch_db)
                                .await
                                .with_context(|| format!(
                                    "Could not get dynamic source addresses in chain with id {}", self.chain_id
                                ))?;
                            addresses.extend(dynamic_sources);
                        }
                    };
                }

                let mut from_block_number = self.from_block_number;
                while from_block_number < to_block_number {
                    let query = Query::new()
                        .from_block(from_block_number)
                        .to_block_excl(to_block_number)
                        .where_logs(
                            LogFilter::all()
                                .and_address(&addresses)
                                .unwrap()
                                .and_topic0(stage.event_topic_0s.clone())
                                .unwrap(),
                        )
                        .select_log_fields([
                            LogField::BlockNumber,
                            LogField::TransactionHash,
                            LogField::Address,
                            LogField::LogIndex,
                            LogField::Topic0,
                            LogField::Topic1,
                            LogField::Topic2,
                            LogField::Topic3,
                            LogField::Data,
                        ])
                        .select_block_fields([BlockField::Timestamp]);

                    let mut attempt = 1usize;
                    let response = loop {
                        match self.hypersync_client.get_events(query.clone()).await {
                            Ok(response) => break response,
                            Err(err) if attempt < HYPERSYNC_MAX_ATTEMPTS => {
                                let delay =
                                    HYPERSYNC_RETRY_BASE_DELAY * 2u32.pow((attempt - 1) as u32);
                                tracing::warn!(
                                    "Could not fetch events from HyperSync in range {} to {} in chain with id {} (attempt {attempt}/{HYPERSYNC_MAX_ATTEMPTS}), retrying in {delay:?}: {err:?}",
                                    self.from_block_number,
                                    to_block_number,
                                    self.chain_id
                                );
                                sleep(delay).await;
                                attempt += 1;
                            }
                            Err(err) => {
                                return Err(err).with_context(|| format!(
                                    "Could not fetch events from HyperSync in range {} to {} in chain with id {} after {attempt} attempt(s)",
                                    self.from_block_number,
                                    to_block_number,
                                    self.chain_id
                                ));
                            }
                        }
                    };

                    processed_events += response.data.len();

                    tip_height = response
                        .archive_height
                        .context("Could not get archive tip height from HyperSync")?;

                    let mut events = vec![];
                    for data in response.data {
                        events.push(
                            ProcessableEvent::new(&self.decoder, data)
                                .context("Could not process event")?,
                        );
                    }

                    self.processor
                        .process(&mut batch_db, events)
                        .await
                        .context("Could not process transactions batch")?;

                    from_block_number = response.next_block.min(to_block_number);
                }
            }

            // poll more slowly when caught up with the tip
            if to_block_number == tip_height {
                tracing::info!("Sleeping before polling again since chain tip was reached");
                sleep(self.poll_interval).await;
            }

            let to_block = self
                .rpc_provider
                .get_block_by_number(BlockNumberOrTag::Number(to_block_number))
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch on-chain block at height {} in chain with id {}",
                        to_block_number, self.chain_id
                    )
                })?
                .with_context(|| {
                    format!(
                        "No on-chain block at height {} in chain with id {}",
                        to_block_number, self.chain_id
                    )
                })?;

            let checkpoint = Checkpoint {
                block_number: to_block.header.number,
                timestamp: DateTime::from_timestamp(to_block.header.timestamp as i64, 0)
                    .unwrap()
                    .naive_utc(),
            };

            batch_db
                .update_checkpointing(checkpoint)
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
                let stale_data_cutoff = checkpoint.timestamp.and_utc().timestamp()
                    - stale_data_config.cutoff_seconds as i64;

                let stale_data_cutoff = DateTime::from_timestamp(stale_data_cutoff, 0)
                    .context("Could not convert stale data cutoff timestamp to DateTime")?
                    .naive_utc();

                let deleted_stale_rows = batch_db
                    .delete_stale_data(stale_data_cutoff)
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

            self.from_block_number = to_block_number;

            let millis_taken = (Instant::now() - instant).as_millis();
            if deleted_stale_rows > 0 {
                tracing::info!(
                    "Deleted {deleted_stale_rows} stale rows and checkpointed at block {} at date {} (processing took {}ms, {} events processed)",
                    checkpoint.block_number,
                    checkpoint.timestamp,
                    processed_events,
                    millis_taken
                );
            } else {
                tracing::info!(
                    "Checkpointed with block number {} at date {} (processing took {}ms, {} events processed)",
                    checkpoint.block_number,
                    checkpoint.timestamp,
                    processed_events,
                    millis_taken
                );
            }
        }
    }
}
