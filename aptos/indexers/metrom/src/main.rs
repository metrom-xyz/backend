use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use aptos_indexer_processor_sdk::{
    aptos_indexer_transaction_stream::{TransactionStream, TransactionStreamConfig},
    aptos_protos::{
        transaction::v1::{Transaction, transaction::TxnData, transaction_payload::Payload},
        util::timestamp::Timestamp,
    },
    server_framework::register_probes_and_metrics_handler,
};
use chrono::DateTime;
use metrom_chain_adapter_client::ChainAdapterClient;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{
    db::Db,
    events::{
        EventHandlerContext, accept_campaign_ownership::handle_accept_campaign_ownership,
        claim_reward::handle_claim_reward, create_points_campaign::handle_create_points_campaign,
        create_rewards_campaign::handle_create_rewards_campaign,
        distribute_reward::handle_distribute_reward, initialize::handle_initialize,
        whitelisted_tokens::handle_set_minimum_token_rate,
    },
    types::Config,
};

mod db;
mod events;
mod types;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(10);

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

    // this is just to make the binary run even with no configured chain,
    // avoiding annoyances with kubernetes
    if indexer_tasks.is_empty() {
        indexer_tasks.spawn(async move { loop {} });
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
    let transaction_stream = TransactionStream::new(indexer_config.clone())
        .await
        .context("Could not initialize transaction stream")?;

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

    let mut tasks = JoinSet::new();

    tasks.spawn(async move {
        register_probes_and_metrics_handler(health_check_port, vec![])
            .in_current_span()
            .await;
        Ok::<(), anyhow::Error>(())
    });

    tasks.spawn(async move {
        loop {
            match transaction_stream.get_next_transaction_batch().await {
                Ok(response) => {
                    for transaction in response.transactions {
                        let version = transaction.version;
                        process_transaction(
                            db.clone(),
                            chain_adapter_client.clone(),
                            chain_id,
                            transaction,
                        )
                        .in_current_span()
                        .await
                        .with_context(|| {
                            format!("Could not process transaction with version {version}")
                        })?;
                    }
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
    });

    while let Some(res) = tasks.join_next().in_current_span().await {
        tracing::error!(
            "Either the healthcheck or indexing tasks stopped, address immediately: {res:?}"
        );
    }

    Ok(())
}

async fn process_transaction(
    db: Db,
    chain_adapter_client: Arc<ChainAdapterClient>,
    chain_id: i32,
    transaction: Transaction,
) -> anyhow::Result<()> {
    if let Some(TxnData::User(ref user_transaction_data)) = transaction.txn_data
        && let Payload::EntryFunctionPayload(entry_function_payload) = user_transaction_data
            .request
            .as_ref()
            .context("No request object in transaction")?
            .payload
            .as_ref()
            .context("No payload object in request")?
            .payload
            .as_ref()
            .context("No payload object in payload")?
    {
        for (i, event) in user_transaction_data.events.iter().enumerate() {
            let event_type = event.type_str.clone();

            let handler_context = EventHandlerContext {
                db: db.clone(),
                chain_id,
                chain_adapter_client: chain_adapter_client.clone(),
                transaction: &transaction,
                payload: entry_function_payload,
                event_index: i,
                event,
            };

            if event_type.contains("metrom::Initialize") {
                handle_initialize(handler_context)
                    .in_current_span()
                    .await
                    .context("Could not process initialize event")?;
            } else if event_type.contains("metrom::CreateRewardsCampaign") {
                handle_create_rewards_campaign(handler_context)
                    .in_current_span()
                    .await
                    .context("Could not process create rewards campaign event")?;
            } else if event_type.contains("metrom::CreatePointsCampaign") {
                handle_create_points_campaign(handler_context)
                    .in_current_span()
                    .await
                    .context("Could not process create points campaign event")?;
            } else if event_type.contains("metrom::SetMinimumRewardTokenRate") {
                handle_set_minimum_token_rate(handler_context, true)
                    .in_current_span()
                    .await
                    .context("Could not process set minimum reward token rate event")?;
            } else if event_type.contains("metrom::SetMinimumFeeTokenRate") {
                handle_set_minimum_token_rate(handler_context, false)
                    .in_current_span()
                    .await
                    .context("Could not process set minimum fee token rate event")?;
            } else if event_type.contains("metrom::AcceptCampaignOwnership") {
                handle_accept_campaign_ownership(handler_context)
                    .in_current_span()
                    .await
                    .context("Could not process accept campaign ownership event")?;
            } else if event_type.contains("metrom::ClaimReward") {
                handle_claim_reward(handler_context)
                    .in_current_span()
                    .await
                    .context("Could not process claim reward event")?;
            } else if event_type.contains("metrom::DistributeReward") {
                handle_distribute_reward(handler_context)
                    .in_current_span()
                    .await
                    .context("Could not process distribute reward event")?;
            }
        }
    }
    Ok(())
}

async fn update_checkpoint(
    db: Db,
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
