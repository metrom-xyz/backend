use std::time::Duration;

use anyhow::{Context, Result};
use diesel_migrations::{EmbeddedMigrations, embed_migrations};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_sui_indexer_sdk::indexer::{IndexerConfig, build_indexer};
use sui_indexer_alt_framework::pipeline::sequential::SequentialConfig;

use crate::{config::Config, metrom::MetromHandler};

mod config;
mod metrom;
mod move_events;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../db/sui-metrom-indexer/migrations");

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let chain_adapter_client = ChainAdapterClient::new(
        config.chain_id,
        config.chain_adapter_url.clone(),
        CHAIN_ADAPTER_TIMEOUT,
    )
    .context("Could not build chain adapter client")?;

    let mut indexer = build_indexer(
        IndexerConfig {
            db: &config.db,
            remote_store_url: config.remote_store_url.as_deref(),
            rpc_api_url: config.rpc_api_url.as_deref(),
            start_checkpoint: config.start_checkpoint,
        },
        &MIGRATIONS,
    )
    .await?;

    indexer
        .sequential_pipeline(
            MetromHandler {
                chain_id: config.chain_id,
                metrom_package_id: config.metrom_package_id,
                chain_adapter_client,
            },
            SequentialConfig::default(),
        )
        .await
        .context("Could not register metrom pipeline")?;

    indexer
        .run()
        .await
        .context("Could not run indexer")?
        .join()
        .await?;

    Ok(())
}
