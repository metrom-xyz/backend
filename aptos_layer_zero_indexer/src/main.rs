use std::collections::HashMap;

use anyhow::{Context, Result};
use metrom_aptos_indexer_sdk::Indexer;
use metrom_commons::types::address::Address;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{db::Db, events::EventsProcessor, types::Config};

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

    let mut tasks = JoinSet::new();

    for (chain_id, config) in config.indexers.into_iter() {
        let tracked_assets: HashMap<String, Address> = config
            .tracked_assets
            .into_iter()
            .map(|(symbol, address)| (symbol, address.0))
            .collect();

        db.upsert_supported_assets(chain_id, tracked_assets.values().copied().collect())
            .await
            .context("Could not insert supported assets in the database")?;

        let processor = EventsProcessor {
            chain_id,
            oft_address: config.oft_address.0,
            usdc_cctp_address: config.usdc_cctp_address.0,
            tracked_assets,
        };

        let indexer = Indexer::new(db.clone(), chain_id, config.base, processor)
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
