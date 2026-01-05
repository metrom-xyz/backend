use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::write_set_change::Change;
use futures::FutureExt;
use metrom_aptos_indexer_sdk::{process, types::IndexerConfig};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{
    cron_scheduler::CronScheduler,
    types::{address::Address, serde::SerdeAddress},
};
use serde::Deserialize;
use tokio::{sync::Mutex, task::JoinSet, time::sleep};
use tracing::Instrument;

use crate::{
    db::Db,
    events::{
        EventHandlerContext, add_liquidity::handle_add_liquidity, create_pool::handle_create_pool,
        create_position::handle_create_position, remove_liquidity::handle_remove_liquidity,
        swap::handle_swap, swap_after::handle_swap_after,
    },
    types::{Config, ContextData},
};

mod db;
mod events;
mod types;

#[derive(Deserialize)]
struct ObjectCoreData {
    owner: SerdeAddress,
}

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);
const DELETE_STALE_DATA_TASK_SLEEP_DURATION: Duration = Duration::from_secs(10);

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

    let mut chain_ids = vec![];
    let mut indexer_configs = HashMap::new();
    for (chain_id, indexer_config) in config.indexers.into_iter() {
        let chain_adapter_client = ChainAdapterClient::new(
            chain_id,
            config.chain_adapter_url.clone(),
            CHAIN_ADAPTER_TIMEOUT,
        )
        .map(Arc::new)
        .with_context(|| {
            format!("Could not instantiate chain adapter client for chain with id {chain_id}")
        })?;

        indexer_configs.insert(
            chain_id,
            IndexerConfig {
                base: indexer_config.base,
                additional_context_data: Arc::new(ContextData {
                    address: indexer_config.additional_context_data.address.0,
                    chain_adapter_client,
                }),
            },
        );

        chain_ids.push(chain_id);
    }

    let mut tasks = JoinSet::new();

    tasks.spawn(
        process(
            db.clone(),
            config.health_check_port,
            indexer_configs,
            |context| async move {
                for (i, transaction) in context.transactions.iter().enumerate() {
                    for event in &transaction.events {
                        let event_type = event.type_str.clone();

                        let handler_context = EventHandlerContext {
                            db: context.db.clone(),
                            chain_id: context.chain_id,
                            chain_adapter_client: context.data.chain_adapter_client.clone(),
                            transaction,
                            event_index: i,
                            event,
                        };

                        if event_type.starts_with(&context.data.event_signature("pool_v3::CreatePoolEvent")) {
                            handle_create_pool(handler_context).await.with_context(|| {
                                format!(
                                    "Could not process create pool event in transaction {}",
                                    transaction.version
                                )
                            })?;
                        } else if event_type.starts_with(
                            &context
                                .data
                                .event_signature("position_v3::CreatePositionEvent"))
                        {
                            handle_create_position(handler_context)
                                .await
                                .with_context(|| {
                                    format!(
                                        "Could not process create position event in transaction {}",
                                        transaction.version
                                    )
                                })?;
                        } else if event_type.starts_with(
                            &context.data.event_signature("pool_v3::AddLiquidityEvent"))
                        {
                            handle_add_liquidity(handler_context)
                                .await
                                .with_context(|| {
                                    format!(
                                        "Could not process add liquidity event in transaction {}",
                                        transaction.version
                                    )
                                })?;
                        } else if event_type.starts_with(
                            &context
                                .data
                                .event_signature("pool_v3::RemoveLiquidityEvent"))
                        {
                            handle_remove_liquidity(handler_context)
                                .await
                                .with_context(|| {
                                    format!(
                                        "Could not process remove liquidity event in transaction {}",
                                        transaction.version
                                    )
                                })?;
                        } else if event_type.starts_with(&context.data.event_signature("pool_v3::SwapEvent")) {
                            handle_swap(handler_context).await.with_context(|| {
                                format!(
                                    "Could not process swap event in transaction {}",
                                    transaction.version
                                )
                            })?;
                        } else if event_type.starts_with(&context.data.event_signature("pool_v3::SwapAfterEvent")) {
                            handle_swap_after(handler_context).await.with_context(|| {
                                format!(
                                    "Could not process swap after event in transaction {}",
                                    transaction.version
                                )
                            })?;
                        }
                    }

                    let mut object_id_to_owners: HashMap<Address, Address> = HashMap::new();
                    for (i, change) in transaction.changes.iter().enumerate() {
                        if let Some(ref change) = change.change
                            && let Change::WriteResource(write) = change
                            && write.type_str == "0x1::object::ObjectCore"
                        {
                            let object_id: Address = write.address.parse().with_context(|| format!(
                                "Could not deserialize object id in transaction with version {} at index {}",
                                transaction.version,
                                i
                            ))?;
                            let data: ObjectCoreData = serde_json::from_str(&write.data).with_context(|| format!(
                                "Could not deserialize object core change set data in transaction with version {} at index {}",
                                transaction.version,
                                i
                            ))?;
                            object_id_to_owners.insert(object_id, data.owner.0);
                        }
                    }

                    context.db.update_position_owners(context.chain_id, transaction, object_id_to_owners)
                        .await
                        .with_context(|| format!(
                            "Could not update position owners in chain with id {}",
                            context.chain_id
                        ))?;

                    }
                Ok(())
            },
        )
        .in_current_span()
        .boxed()
    );

    struct DeleteStaleDataParams {
        chain_ids: Vec<i32>,
        db: Db,
        cutoff_seconds: u64,
    }

    let delete_stale_data_task = CronScheduler::new(
        config.stale_data.delete_task_schedule,
        Arc::new(DeleteStaleDataParams {
            chain_ids,
            db: db.clone(),
            cutoff_seconds: config.stale_data.cutoff_seconds,
        }),
        |_, params| {
            async move {
                if let Err(err) = params
                    .db
                    .delete_stale_data(&params.chain_ids, params.cutoff_seconds)
                    .await
                {
                    tracing::error!(
                        "An error occurred while executing a delete stale data task: {err:?}"
                    )
                }
            }
            .in_current_span()
            .boxed()
        },
    )
    .map(Mutex::new)
    .map(Arc::new)
    .expect("Could not setup cron-scheduled stale data deletion task");

    tasks.spawn(
        async move {
            loop {
                sleep(DELETE_STALE_DATA_TASK_SLEEP_DURATION).await;

                if let Err(err) = delete_stale_data_task.lock().await.run_if_allowed().await {
                    tracing::error!(
                        "An error occurred while running the delete stale data task if allowed by the cron expression: {err:?}"
                    )
                }
            }
        }
        .in_current_span(),
    );

    if let Some(res) = tasks.join_next().in_current_span().await {
        match res {
            Ok(res) => match res {
                Ok(_) => tracing::error!("A task stopped"),
                Err(err) => tracing::error!("A task errored: {err:?}"),
            },
            Err(err) => tracing::error!("A task errored while joining: {err:?}"),
        };
    }

    Ok(())
}
