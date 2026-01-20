use anyhow::Context;
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::{TransactionStream, TransactionStreamConfig},
    aptos_protos::transaction::v1::transaction::TxnData,
};
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use serde::{Deserialize, Serialize};

use crate::{
    cache::{CachedEventsSource, fs::FsCachedEventsSource, get_cache_hash},
    traits::ProcessableTransaction,
    types::EventsCacheConfig,
};

#[derive(Serialize, Deserialize)]
pub struct EventsBatch {
    pub from_version: u64,
    pub to_version: u64,
    pub to_timestamp: Option<NaiveDateTime>,
    pub processable_transactions: Vec<ProcessableTransaction>,
}

pub struct EventsSource {
    chain_id: i32,
    cache: Option<Box<dyn CachedEventsSource>>,
    stream: TransactionStream,
}

impl EventsSource {
    pub async fn new(
        chain_id: i32,
        cache_config: Option<EventsCacheConfig>,
        db_starting_version: Option<u64>,
        transaction_stream_config: TransactionStreamConfig,
    ) -> anyhow::Result<Self> {
        let cache: Option<Box<dyn CachedEventsSource>> = if let Some(config) = cache_config {
            let cache_hash = get_cache_hash(
                transaction_stream_config.starting_version,
                transaction_stream_config.transaction_filter.as_ref(),
            )
            .context("Could not hash transaction filter config")?;

            match config {
                EventsCacheConfig::Filesystem { path } => Some(Box::new(
                    FsCachedEventsSource::new(path, cache_hash)
                        .context("Could not initialize filesystem cache source")?,
                )),
            }
        } else {
            None
        };

        let stream_starting_version = match (db_starting_version, &cache) {
            // No DB starting version but cache present, we start streaming at the
            // cache's end block + 1 if the cache is not empty, otherwise from the
            // transaction service stream
            (None, Some(cache)) => {
                if cache.is_empty() {
                    transaction_stream_config.starting_version.unwrap_or(0)
                } else {
                    cache
                        .end_version()
                        .context("Could not get cache end version")?
                        + 1
                }
            }
            // Both DB starting version and cache present, we start streaming at
            // the last possible moment between the cache and the checkpoint
            (Some(db_starting_version), Some(cache)) => if cache.is_empty() {
                db_starting_version + 1
            } else {
                cache
                    .end_version()
                    .context("Could not get cache end version")?
                    + 1
            }
            .max(db_starting_version + 1),
            // DB starting version only, we stream from that + 1
            (Some(db_starting_version), None) => db_starting_version + 1,
            // No DB starting version nor cache, we stream from the 0 block
            (None, None) => transaction_stream_config.starting_version.unwrap_or(0),
        };

        let stream = TransactionStream::new(TransactionStreamConfig {
            starting_version: Some(stream_starting_version),
            ..transaction_stream_config
        })
        .await
        .with_context(|| {
            format!("Failed to initialize transaction stream step for chain {chain_id}")
        })?;

        Ok(Self {
            chain_id,
            cache,
            stream,
        })
    }

    pub async fn get_next_batch(&mut self) -> anyhow::Result<EventsBatch> {
        if let Some(cache) = &mut self.cache
            && let Some(next_batch) = cache
                .next_batch()
                .await
                .context("Could not get next batch from cache")?
        {
            return Ok(next_batch);
        }

        loop {
            match self
                .stream
                .get_next_transaction_batch()
                .await
                .context("Failed to fetch live transactions")
            {
                Ok(response) => {
                    let remote_chain_id = response.chain_id;
                    if remote_chain_id != self.chain_id as u64 {
                        anyhow::bail!(
                            "Chain id mismatch from transactions streaming service: expected {}, got {}",
                            self.chain_id,
                            remote_chain_id
                        );
                    }

                    let to_timestamp = if let Some(timestamp) = response.end_txn_timestamp {
                        Some(
                            DateTime::from_timestamp(timestamp.seconds, timestamp.nanos as u32)
                                .unwrap()
                                .naive_utc(),
                        )
                    } else {
                        None
                    };

                    let mut batch = EventsBatch {
                        from_version: response.start_version,
                        to_version: response.end_version,
                        to_timestamp,
                        processable_transactions: vec![],
                    };

                    for transaction in response.transactions {
                        if let Some(TxnData::User(user_transaction_data)) = transaction.txn_data {
                            let request = user_transaction_data
                                .request
                                .context("No request object in transaction")?;

                            let sender: Address = request
                                .sender
                                .parse()
                                .context("Could not parse transaction sender")?;

                            let changes = transaction
                                .info
                                .context("Could not get transaction info")?
                                .changes;

                            let timestamp = transaction.timestamp.with_context(|| {
                                format!(
                                    "No timestamp for transaction with version {}",
                                    transaction.version
                                )
                            })?;
                            let timestamp = DateTime::from_timestamp(
                                timestamp.seconds,
                                timestamp.nanos as u32,
                            )
                            .context("Could not build chrono timestamp from transaction timestamp")?
                            .naive_utc();

                            let version = transaction.version;

                            batch.processable_transactions.push(ProcessableTransaction {
                                timestamp,
                                version,
                                block_number: transaction.block_height,
                                sender,
                                events: user_transaction_data.events,
                                changes,
                            });
                        };
                    }

                    if let Some(cache) = &mut self.cache {
                        cache.append_batch(&batch).await.with_context(|| {
                            format!(
                                "Could not append batch from version {} to {} to cache",
                                batch.from_version, batch.to_version
                            )
                        })?;
                    }

                    return Ok(batch);
                }
                Err(_) => {
                    self.stream
                        .reconnect_to_grpc_with_retries()
                        .await
                        .context("Could not reconnect to transaction stream service")?;
                }
            }
        }
    }
}
