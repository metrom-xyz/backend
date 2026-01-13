use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::{TransactionStream, TransactionStreamConfig},
    aptos_protos::transaction::v1::transaction::TxnData,
    server_framework::register_probes_and_metrics_handler,
};
use chrono::DateTime;
use metrom_commons::types::address::Address;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{
    node_api_client::NodeApiClient,
    types::{
        AptosIndexerDb, BatchAptosIndexerDb, Checkpoint, EventHandlerContext, IndexerConfig,
        ProcessableTransaction,
    },
};

pub mod node_api_client;
pub mod types;
pub mod utils;

pub async fn process<D, A, P, F>(
    db: D,
    health_check_port: u16,
    configs: HashMap<i32, IndexerConfig<A>>,
    handle_transactions: P,
) -> anyhow::Result<()>
where
    D: AptosIndexerDb,
    A: Clone + Send + Sync + 'static,
    P: Fn(EventHandlerContext<D::BatchDb, A>) -> F + Clone + Send + Sync + 'static,
    F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    let mut tasks = JoinSet::new();

    tasks.spawn(async move {
        register_probes_and_metrics_handler(health_check_port, vec![]).await;
        Ok::<(), anyhow::Error>(())
    });

    for (chain_id, indexer_config) in configs {
        tasks.spawn(
            start_indexer(
                db.clone(),
                chain_id,
                indexer_config,
                handle_transactions.clone(),
            )
            .instrument(error_span!("indexer", chain = chain_id)),
        );
    }

    if let Some(res) = tasks.join_next().in_current_span().await {
        anyhow::bail!("An indexing task stopped, address immediately: {res:?}");
    }

    Ok(())
}

async fn start_indexer<D, A, P, F>(
    db: D,
    chain_id: i32,
    indexer_config: IndexerConfig<A>,
    handle_transactions: P,
) -> anyhow::Result<()>
where
    D: AptosIndexerDb,
    A: Clone + Send + Sync + 'static,
    P: Fn(EventHandlerContext<D::BatchDb, A>) -> F + Send + Sync + 'static,
    F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    let transaction_stream = TransactionStream::new(indexer_config.base.clone())
        .await
        .context("Could not initialize transaction service")?;

    let remote_chain_id = transaction_stream
        .get_chain_id()
        .await
        .map(|chain_id| chain_id as i32)
        .with_context(|| format!("Failed to fetch chain id for chain {chain_id}"))?;
    if remote_chain_id != chain_id {
        anyhow::bail!(
            "Chain id mismatch from transactions streaming service: expected {chain_id}, got {remote_chain_id}"
        );
    }

    let node_api_client = NodeApiClient::new(
        indexer_config.node_api_url.clone(),
        indexer_config.base.auth_token.clone(),
    )
    .context("Could not instantiate the Aptos node API client")?;

    let db_starting_version = db
        .get_latest_indexed_version(chain_id)
        .await
        .with_context(|| {
            format!("Failed to get starting version from the database for chain {chain_id}")
        })?;

    let mut transaction_stream = TransactionStream::new(TransactionStreamConfig {
        starting_version: db_starting_version.or(indexer_config.base.starting_version),
        ..indexer_config.base
    })
    .await
    .with_context(|| {
        format!("Failed to initialize transaction stream step for chain {chain_id}")
    })?;

    loop {
        match transaction_stream.get_next_transaction_batch().await {
            Ok(response) => {
                tracing::info!(
                    "Received batch from version {} to {} (range: {}) with {} transactions ({} bytes)",
                    response.start_version,
                    response.end_version,
                    response.end_version - response.start_version,
                    response.transactions.len(),
                    response.size_in_bytes
                );

                let batch_db = db
                    .begin_indexing_batch()
                    .await
                    .map(Arc::new)
                    .with_context(|| format!("Could not begin indexing batch"))?;

                let mut context = EventHandlerContext {
                    chain_id,
                    db: batch_db.clone(),
                    data: indexer_config.additional_context_data.clone(),
                    transactions: vec![],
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
                        let timestamp =
                            DateTime::from_timestamp(timestamp.seconds, timestamp.nanos as u32)
                                .context(
                                    "Could not build chrono timestamp from transaction timestamp",
                                )?
                                .naive_utc();

                        let version = transaction.version;

                        context.transactions.push(ProcessableTransaction {
                            timestamp,
                            version,
                            block_number: transaction.block_height,
                            sender,
                            events: user_transaction_data.events,
                            changes,
                        });
                    };
                }

                handle_transactions(context)
                    .await
                    .context("Could not process transactions batch")?;

                let last_tx_timestamp = if let Some(batch_end_timestamp) =
                    response.end_txn_timestamp
                {
                    DateTime::from_timestamp(
                        batch_end_timestamp.seconds,
                        batch_end_timestamp.nanos as u32,
                    )
                    .context("Could not convert last transaction in batch timestamp to DateTime")?
                    .naive_utc()
                } else {
                    node_api_client
                        .fetch_timestamp_at_version(response.end_version)
                        .await
                        .with_context(|| {
                            format!(
                                "Could not fetch timestamp for transaction at version {}",
                                response.end_version
                            )
                        })?
                };
                let last_tx_version = response.end_version;

                let stale_data_cutoff = if let Some(stale_data_cutoff_seconds) =
                    indexer_config.stale_data_cutoff_seconds
                {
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
                    .with_context(|| {
                        format!("Could not update checkpoint for chain with id {chain_id}")
                    })?;

                tracing::info!(
                    "Deleted {deleted_stale_rows} stale rows and persisted checkpoint with tx version {last_tx_version} at date {last_tx_timestamp}"
                );
            }
            Err(err) => {
                // TransactionStream closes connections every 5 minutes. We should try to reconnect
                transaction_stream
                    .reconnect_to_grpc_with_retries()
                    .await
                    .with_context(|| {
                        format!("Could not reconnect to transaction stream: {err:?}")
                    })?;
            }
        }
    }
}
