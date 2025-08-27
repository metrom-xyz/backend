use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::Context;
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::{TransactionStream, TransactionStreamConfig},
    aptos_protos::{
        transaction::v1::{transaction::TxnData, transaction_payload::Payload},
        util::timestamp::Timestamp,
    },
    server_framework::register_probes_and_metrics_handler,
};
use chrono::DateTime;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::types::{AptosIndexerDb, EventHandlerContext, ProcessableTransaction};

pub mod types;
pub mod utils;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn process<D, P, F>(
    db: D,
    chain_adapter_url: String,
    health_check_port: u16,
    configs: HashMap<String, TransactionStreamConfig>,
    handle_transactions: P,
) -> anyhow::Result<()>
where
    D: AptosIndexerDb,
    P: Fn(EventHandlerContext<D>) -> F + Clone + Send + Sync + 'static,
    F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    let mut tasks = JoinSet::new();

    tasks.spawn(async move {
        register_probes_and_metrics_handler(health_check_port, vec![])
            .in_current_span()
            .await;
        Ok::<(), anyhow::Error>(())
    });

    for (chain_name, indexer_config) in configs {
        tasks.spawn(
            start_indexer(
                db.clone(),
                chain_adapter_url.clone(),
                chain_name.clone(),
                indexer_config,
                handle_transactions.clone(),
            )
            .instrument(error_span!("indexer", chain = chain_name)),
        );
    }

    while let Some(res) = tasks.join_next().in_current_span().await {
        tracing::error!("An indexing task stopped, address immediately: {res:?}");
    }

    Ok(())
}

async fn start_indexer<D, P, F>(
    db: D,
    chain_adapter_url: String,
    chain_name: String,
    indexer_config: TransactionStreamConfig,
    handle_transactions: P,
) -> anyhow::Result<()>
where
    D: AptosIndexerDb,
    P: Fn(EventHandlerContext<D>) -> F + Send + Sync + 'static,
    F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
{
    let transaction_stream = TransactionStream::new(indexer_config.clone())
        .await
        .context("Could not initialize transaction service")?;

    let chain_id = transaction_stream
        .get_chain_id()
        .in_current_span()
        .await
        .map(|chain_id| chain_id as i32)
        .with_context(|| format!("Failed to fetch chain id for chain {chain_name}"))?;

    let chain_adapter_client =
        ChainAdapterClient::new(chain_id, chain_adapter_url, CHAIN_ADAPTER_TIMEOUT)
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

    let mut transaction_stream = TransactionStream::new(TransactionStreamConfig {
        starting_version: db_starting_version.or(indexer_config.starting_version),
        ..indexer_config
    })
    .in_current_span()
    .await
    .with_context(|| {
        format!("Failed to initialize transaction stream step for chain {chain_name}")
    })?;

    loop {
        match transaction_stream.get_next_transaction_batch().await {
            Ok(response) => {
                let mut context = EventHandlerContext {
                    chain_id,
                    db: db.clone(),
                    chain_adapter_client: chain_adapter_client.clone(),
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

                        if let Payload::EntryFunctionPayload(entry_function_payload) = request
                            .payload
                            .context("No payload object in request")?
                            .payload
                            .context("No payload object in payload")?
                        {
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

                            context.transactions.push(ProcessableTransaction {
                                timestamp,
                                version,
                                block_number: transaction.block_height,
                                sender,
                                payload: entry_function_payload,
                                events: user_transaction_data.events,
                            });
                        }
                    }
                }

                handle_transactions(context)
                    .in_current_span()
                    .await
                    .context("Could not process transactions batch")?;

                update_checkpoint(
                    db.clone(),
                    chain_id,
                    response.end_version,
                    response.end_txn_timestamp,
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
    last_transaction_timestamp: Option<Timestamp>,
) -> anyhow::Result<()> {
    let last_transaction_timestamp = if let Some(ref timestamp) = last_transaction_timestamp {
        Some(
            DateTime::from_timestamp(timestamp.seconds, timestamp.nanos as u32).with_context(
                || format!(
                        "Could not convert last transaction timestamp with seconds {} and nanos {} to chrono::DateTime",
                        timestamp.seconds,
                        timestamp.nanos,
                    )
                )?.naive_utc()
        )
    } else {
        None
    };

    db.update_checkpoint(chain_id, last_success_version, last_transaction_timestamp)
        .in_current_span()
        .await
        .with_context(|| {
            format!("Could not insert or update checkpoint for chain with id {chain_id}")
        })?;

    Ok(())
}
