mod datasource;
mod db;
mod instructions;
mod processor;
mod types;
mod utils;

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use carbon_core::pipeline::Pipeline;
use carbon_log_metrics::LogMetrics;
use carbon_metrom_decoder::{MetromDecoder, PROGRAM_ID};
use metrom_chain_adapter_client::ChainAdapterClient;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, error_span};

use crate::{
    datasource::MetromIndexerDatasource,
    db::Db,
    processor::{MetromBlockDetailsProcessor, MetromInstructionProcessor},
    types::Config,
};

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let mut tasks = JoinSet::new();

    for (chain_id, chain_config) in config.chains {
        let chain_adapter_client = ChainAdapterClient::new(
            chain_id,
            config.chain_adapter_url.clone(),
            CHAIN_ADAPTER_TIMEOUT,
        )
        .with_context(|| {
            format!("Could not instantiate chain adapter client for chain with id {chain_id}")
        })?;

        let db = Arc::new(
            Db::connect(
                config.db.connection_string.clone(),
                config.db.ca_certificate_path.clone(),
                config.db.pool_size,
            )
            .await
            .expect("Could not connect to the database"),
        );

        let start_slot = db
            .get_latest_indexed_slot(chain_id)
            .await
            .context("Could not fetch latest indexed slot")?
            .unwrap_or(chain_config.start_slot);
        tracing::info!("Starting slot: {start_slot}");

        let cancel = CancellationToken::new();

        let instruction_processor = MetromInstructionProcessor::new(
            chain_id,
            db.clone(),
            chain_adapter_client,
            cancel.clone(),
        );
        let block_details_processor =
            MetromBlockDetailsProcessor::new(chain_id, db, cancel.clone());

        let mut pipeline = Pipeline::builder()
            .datasource(MetromIndexerDatasource::new(
                chain_config.rpc_url,
                PROGRAM_ID,
                start_slot,
            ))
            .instruction(MetromDecoder, instruction_processor)
            .block_details(block_details_processor)
            .metrics(Arc::new(LogMetrics::new()))
            .datasource_cancellation_token(cancel)
            .build()?;

        tasks.spawn(async move {
            pipeline
                .run()
                .instrument(error_span!("indexer", chain = chain_id))
                .await
        });
    }

    if let Some(res) = tasks.join_next().await {
        panic!("A task unexpectedly stopped, address immediately: {res:?}");
    }

    Ok(())
}
