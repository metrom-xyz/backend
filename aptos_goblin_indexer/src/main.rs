use anyhow::{Context, Result};
use metrom_aptos_indexer_sdk::Indexer;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{cache::Cache, db::Db, events::EventsProcessor, types::Config};

mod batch_db;
mod cache;
mod db;
mod entities;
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

    let mut tasks = JoinSet::new();

    if config.indexers.is_empty() {
        tracing::warn!("No indexer chain configs provided, idling");
        std::future::pending::<()>().await;
    }

    for (chain_id, indexer_config) in config.indexers.into_iter() {
        let processor =
            EventsProcessor::new(chain_id, indexer_config.goblin_address, Cache::default());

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
