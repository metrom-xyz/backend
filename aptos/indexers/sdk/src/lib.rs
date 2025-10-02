use std::collections::HashMap;

use anyhow::Context;
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::{TransactionStream, TransactionStreamConfig},
    aptos_protos::transaction::v1::transaction::TxnData,
    server_framework::register_probes_and_metrics_handler,
};
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::types::{AptosIndexerDb, EventHandlerContext, IndexerConfig, ProcessableTransaction};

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
    P: Fn(EventHandlerContext<D, A>) -> F + Clone + Send + Sync + 'static,
    F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    let mut tasks = JoinSet::new();

    tasks.spawn(async move {
        register_probes_and_metrics_handler(health_check_port, vec![])
            .in_current_span()
            .await;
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

    while let Some(res) = tasks.join_next().in_current_span().await {
        tracing::error!("An indexing task stopped, address immediately: {res:?}");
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
    P: Fn(EventHandlerContext<D, A>) -> F + Send + Sync + 'static,
    F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    let transaction_stream = TransactionStream::new(indexer_config.base.clone())
        .await
        .context("Could not initialize transaction service")?;

    let remote_chain_id = transaction_stream
        .get_chain_id()
        .in_current_span()
        .await
        .map(|chain_id| chain_id as i32)
        .with_context(|| format!("Failed to fetch chain id for chain {chain_id}"))?;
    if remote_chain_id != chain_id {
        anyhow::bail!(
            "Chain id mismatch from transactions streaming service: expected {chain_id}, got {remote_chain_id}"
        );
    }

    let db_starting_version = db
        .get_latest_indexed_version(chain_id)
        .in_current_span()
        .await
        .with_context(|| {
            format!("Failed to get starting version from the database for chain {chain_id}")
        })?;

    let mut transaction_stream = TransactionStream::new(TransactionStreamConfig {
        starting_version: db_starting_version.or(indexer_config.base.starting_version),
        ..indexer_config.base
    })
    .in_current_span()
    .await
    .with_context(|| {
        format!("Failed to initialize transaction stream step for chain {chain_id}")
    })?;

    loop {
        match transaction_stream.get_next_transaction_batch().await {
            Ok(response) => {
                let mut context = EventHandlerContext {
                    chain_id,
                    db: db.clone(),
                    data: indexer_config.additional_context_data.clone(),
                    transactions: vec![],
                };

                if response.transactions.is_empty() {
                    continue;
                }

                let mut last_user_transaction_timestamp = None;
                let mut last_user_transaction_version = 0;
                for transaction in response.transactions {
                    if let Some(TxnData::User(user_transaction_data)) = transaction.txn_data {
                        let request = user_transaction_data
                            .request
                            .context("No request object in transaction")?;

                        let sender: Address = request
                            .sender
                            .parse()
                            .context("Could not parse transaction sender")?;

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
                        });

                        last_user_transaction_version = transaction.version;
                        last_user_transaction_timestamp = transaction.timestamp;
                    };
                }

                if last_user_transaction_timestamp.is_none() {
                    anyhow::bail!(
                        "No timestamp attached to last user transaction in batch with version {last_user_transaction_version}"
                    );
                }

                let last_user_transaction_timestamp = last_user_transaction_timestamp.unwrap();
                let last_user_transaction_timestamp = DateTime::from_timestamp(
                    last_user_transaction_timestamp.seconds,
                    last_user_transaction_timestamp.nanos as u32,
                )
                .context("Could not build chrono timestamp from transaction timestamp")?
                .naive_utc();

                handle_transactions(context)
                    .in_current_span()
                    .await
                    .context("Could not process transactions batch")?;

                update_checkpoint(
                    db.clone(),
                    chain_id,
                    response.end_version,
                    last_user_transaction_timestamp,
                )
                .in_current_span()
                .await
                .context("Could not update checkpoint")?;
                tracing::info!("Indexed batch up to version {}", response.end_version);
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

async fn update_checkpoint<D: AptosIndexerDb>(
    db: D,
    chain_id: i32,
    last_success_version: u64,
    last_transaction_timestamp: NaiveDateTime,
) -> anyhow::Result<()> {
    db.update_checkpoint(chain_id, last_success_version, last_transaction_timestamp)
        .in_current_span()
        .await
        .with_context(|| {
            format!("Could not insert or update checkpoint for chain with id {chain_id}")
        })?;

    Ok(())
}
