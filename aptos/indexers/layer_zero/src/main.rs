use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result};
use metrom_aptos_indexer_sdk::{process, types::IndexerConfig};
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::{
    db::Db,
    events::{
        EventHandlerContext, handle_standard_receive, handle_standard_send,
        handle_usdc_cctp_receive, handle_usdc_cctp_send,
    },
    types::{Config, ContextData},
};

mod db;
mod events;
mod types;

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
        let tracked_assets: HashMap<String, Address> = indexer_config
            .additional_context_data
            .tracked_assets
            .into_iter()
            .map(|(symbol, address)| (symbol, address.0))
            .collect();

        db.upsert_supported_assets(chain_id, tracked_assets.values().copied().collect())
            .await
            .context("Could not insert supported assets in the database")?;

        indexer_configs.insert(
            chain_id,
            IndexerConfig {
                base: indexer_config.base,
                additional_context_data: Arc::new(ContextData {
                    oft_address: indexer_config.additional_context_data.oft_address.0,
                    usdc_cctp_address: indexer_config.additional_context_data.usdc_cctp_address.0,
                    tracked_assets,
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
                        transaction,
                        event_index: i,
                        event,
                    };

                    if event_type == context.data.oft_event_signature("coin_bridge::SendEvent") {
                        handle_standard_send(&context.data.tracked_assets, handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process standard send event")?;
                    } else if event_type
                        == context
                            .data
                            .oft_event_signature("coin_bridge::ReceiveEvent")
                    {
                        handle_standard_receive(&context.data.tracked_assets, handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process standard receive event")?;
                    } else if event_type
                        == context
                            .data
                            .usdc_cctp_event_signature("token_messenger::DepositForBurn")
                    {
                        handle_usdc_cctp_send(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process USDC CCTP send event")?;
                    } else if event_type
                        == context
                            .data
                            .usdc_cctp_event_signature("token_messenger::MintAndWithdraw")
                    {
                        handle_usdc_cctp_receive(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process USDC CCTP receive event")?;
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
