use std::sync::Arc;

use anyhow::{Context, Result};
use metrom_aptos_indexer_sdk::{process, types::IndexerConfig};
use tracing::Instrument;

use crate::{
    db::Db,
    events::{
        EventHandlerContext, burn::handle_burn, mint::handle_mint,
        reserve_data_updated::handle_reserve_data_updated,
        reserve_initialized::handle_reserve_initialized,
    },
    types::{Config, ContextData},
};

mod db;
mod events;
mod types;
mod utils;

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

    process(
        db.clone(),
        config.chain_adapter_url,
        config.health_check_port,
        config
            .indexers
            .into_iter()
            .map(|(chain_name, config)| {
                (
                    chain_name,
                    IndexerConfig {
                        base: config.base,
                        additional_context_data: Arc::new(ContextData {
                            pool_address: config.additional_context_data.pool_address.0,
                        }),
                    },
                )
            })
            .collect(),
        |context| async move {
            for transaction in context.transactions.iter() {
                for (i, event) in transaction.events.iter().enumerate() {
                    let event_type = event.type_str.clone();

                    let handler_context = EventHandlerContext {
                        db: context.db.clone(),
                        chain_id: context.chain_id,
                        chain_adapter_client: context.chain_adapter_client.clone(),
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
                            .in_current_span()
                            .await
                            .context("Could not process initialize event")?;
                    } else if event_type == context.data.pool_event_signature("token_base::Mint") {
                        handle_mint(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process mint event")?;
                    } else if event_type == context.data.pool_event_signature("token_base::Burn") {
                        handle_burn(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process withdraw event")?;
                    } else if event_type
                        == context
                            .data
                            .pool_event_signature("pool_logic::ReserveDataUpdated")
                    {
                        handle_reserve_data_updated(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process reserve data updated event")?;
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
