use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use metrom_aptos_indexer_sdk::{process, types::IndexerConfig};
use metrom_chain_adapter_client::ChainAdapterClient;
use tracing::Instrument;

use crate::{
    db::Db,
    events::{
        EventHandlerContext, burn::handle_burn, mint::handle_mint,
        reserve_data_updated::handle_reserve_data_updated,
        reserve_initialized::handle_reserve_initialized, transfer::handle_transfer,
    },
    types::{Config, ContextData},
};

mod db;
mod events;
mod types;
mod utils;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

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
                node_api_url: indexer_config.node_api_url,
                stale_data_cutoff_seconds: indexer_config.stale_data_cutoff_seconds,
                additional_context_data: Arc::new(ContextData {
                    pool_address: indexer_config.additional_context_data.pool_address.0,
                    chain_adapter_client,
                }),
            },
        );
    }

    process(
        db.clone(),
        config.health_check_port,
        indexer_configs,
        |context| async move {
            for transaction in context.transactions.iter() {
                for (i, event) in transaction.events.iter().enumerate() {
                    let event_type = event.type_str.clone();

                    let handler_context = EventHandlerContext {
                        db: context.db.clone(),
                        chain_id: context.chain_id,
                        chain_adapter_client: context.data.chain_adapter_client.clone(),
                        transaction,
                        event_index: i,
                        event,
                    };

                    if event_type
                        == context
                            .data
                            .pool_event_signature("pool_token_logic::ReserveInitialized")
                    {
                        handle_reserve_initialized(handler_context)
                            .await
                            .with_context(|| {
                                format!(
                                    "Could not process reserve initialization event on transaction {}",
                                    transaction.version
                                )
                            })?;
                    } else if event_type
                        == context
                            .data
                            .pool_event_signature("pool_logic::ReserveDataUpdated")
                    {
                        handle_reserve_data_updated(handler_context)
                            .await
                            .with_context(|| {
                                format!(
                                    "Could not process reserve data update event on transaction {}",
                                    transaction.version
                                )
                            })?;
                    } else if event_type
                        == context.data.pool_event_signature("token_base::Mint")
                    {
                        handle_mint(handler_context).await.with_context(|| {
                            format!(
                                "Could not process mint event on transaction {}",
                                transaction.version
                            )
                        })?;
                    } else if event_type
                        == context.data.pool_event_signature("token_base::Burn")
                    {
                        handle_burn(handler_context).await.with_context(|| {
                            format!(
                                "Could not process burn event on transaction {}",
                                transaction.version
                            )
                        })?;
                    } else if event_type
                        == context.data.pool_event_signature("token_base::Transfer")
                    {
                        handle_transfer(handler_context).await.with_context(|| {
                            format!(
                                "Could not process transfer event on transaction {}",
                                transaction.version
                            )
                        })?;
                    }
                }
            }

            Ok(())
        },
    )
    .in_current_span()
    .await?;

    Ok(())
}
