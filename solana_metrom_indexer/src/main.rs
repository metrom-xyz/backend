mod db;
mod instructions;
mod processor;
mod types;

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use carbon_core::pipeline::Pipeline;
use carbon_log_metrics::LogMetrics;
use carbon_metrom_decoder::{MetromDecoder, PROGRAM_ID};
use metrom_chain_adapter_client::ChainAdapterClient;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, error_span};

use metrom_solana_indexer_sdk::{datasource::SignatureDatasource, utils::build_rate_limiter};
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_commitment_config::CommitmentConfig;

use crate::{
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

        let rpc = Arc::new(RpcClient::new_with_commitment(
            chain_config.rpc_url,
            CommitmentConfig::finalized(),
        ));
        let rate_limiter = build_rate_limiter(chain_config.max_rps);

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
            .datasource(SignatureDatasource::new(
                rpc,
                PROGRAM_ID,
                start_slot,
                rate_limiter,
                Duration::from_secs(chain_config.poll_interval_seconds),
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
