mod batch_db;
mod cache;
mod db;
mod entities;
mod processor;
mod types;
mod utils;

use anyhow::Context;
use metrom_hypersync_indexer_sdk::Indexer;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::processor::EventsProcessor;
use crate::types::Config;

use crate::db::Db;

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(
        config.db.connection_string,
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .expect("Could not connect to the database");

    let mut tasks = JoinSet::new();

    for (chain_id, indexer_config) in config.chains {
        let processor =
            EventsProcessor::new(chain_id, &db, indexer_config.nft_position_manager_address)
                .await
                .with_context(|| {
                    format!("Could not initialize events processor for chain with id {chain_id}")
                })?;

        let indexer = Indexer::new(
            db.clone(),
            chain_id,
            config.hypersync_api_token.clone(),
            indexer_config.base,
            processor,
        )
        .await
        .with_context(|| format!("Could not initialize indexer in chain with id {chain_id}"))?;

        tasks.spawn(
            indexer
                .index()
                .instrument(error_span!("indexer", chain = chain_id)),
        );
    }

    if let Some(res) = tasks.join_next().in_current_span().await {
        anyhow::bail!("An indexing task stopped, address immediately: {res:?}");
    }

    Ok(())
}
