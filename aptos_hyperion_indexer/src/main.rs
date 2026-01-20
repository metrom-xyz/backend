use std::time::Duration;

use anyhow::{Context, Result};
use metrom_aptos_indexer_sdk::Indexer;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::serde::SerdeAddress;
use serde::Deserialize;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{cache::Cache, db::Db, events::EventsProcessor, types::Config};

mod batch_db;
mod cache;
mod db;
mod entities;
mod events;
mod types;

#[derive(Deserialize)]
struct ObjectCoreData {
    owner: SerdeAddress,
}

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

    let mut tasks = JoinSet::new();

    for (chain_id, indexer_config) in config.indexers.into_iter() {
        let chain_adapter_client = ChainAdapterClient::new(
            chain_id,
            config.chain_adapter_url.clone(),
            CHAIN_ADAPTER_TIMEOUT,
        )
        .with_context(|| {
            format!("Could not instantiate chain adapter client for chain with id {chain_id}")
        })?;

        let all_position_ids = db.get_all_position_ids(chain_id).await.with_context(|| {
            format!("Could not fetch all position ids in chain with id {chain_id}")
        })?;

        let processor = EventsProcessor::new(
            chain_id,
            indexer_config.hyperion_address,
            chain_adapter_client,
            Cache::new(all_position_ids),
        );

        let indexer = Indexer::new(db.clone(), chain_id, indexer_config.base, processor)
            .await
            .with_context(|| format!("Could not initialize indexer in chain with id {chain_id}"))?;

        tasks.spawn(
            indexer
                .index()
                .instrument(error_span!("index", chain = chain_id)),
        );
    }

    if let Some(res) = tasks.join_next().in_current_span().await {
        anyhow::bail!("An indexing task stopped, address immediately: {res:?}");
    }

    Ok(())
}
