mod api;
mod batch_db;
mod cache;
mod compactor;
mod db;
mod entities;
mod hypersync;
mod pool;
mod processor;
mod types;
mod utils;
mod worker;

use std::{collections::HashMap, sync::Arc, time::Duration};

use metrom_chain_adapter_client::ChainAdapterClient;
use tokio::net::TcpListener;

use crate::{
    api::{ApiState, router},
    compactor::Compactor,
    db::Db,
    hypersync::RateLimitedHyperSyncClient,
    pool::WorkerPool,
    types::Config,
};

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(
        config.db.connection_string,
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .expect("Could not connect to the database");

    let chains = Arc::new(
        config
            .chains
            .into_iter()
            .map(|(chain_id, chain_config)| {
                let hypersync = RateLimitedHyperSyncClient::new(
                    chain_id,
                    config.hypersync_api_token.clone(),
                    config.max_requests_per_minute,
                )
                .unwrap_or_else(|err| {
                    panic!("Could not build HyperSync client for chain {chain_id}: {err:?}")
                });
                let chain_adapter_client = Arc::new(
                    ChainAdapterClient::new(
                        chain_id,
                        config.chain_adapter_url.clone(),
                        CHAIN_ADAPTER_TIMEOUT,
                    )
                    .unwrap_or_else(|err| {
                        panic!("Could not build chain adapter client for chain {chain_id}: {err:?}")
                    }),
                );
                (chain_id, (hypersync, chain_config, chain_adapter_client))
            })
            .collect::<HashMap<_, _>>(),
    );

    let pool = WorkerPool::new(db.clone(), chains.clone(), config.pool_poll_interval_seconds);
    tokio::spawn(async move {
        if let Err(err) = pool.run().await {
            panic!("Worker pool errored: {err:?}");
        }
    });

    let compactor = Compactor::new(
        db.clone(),
        chains.clone(),
        config.compactor_run_interval_seconds,
        config.stale_task_retention_seconds,
    );
    tokio::spawn(async move {
        if let Err(err) = compactor.run().await {
            panic!("Compactor errored: {err:?}");
        }
    });

    let api_state = Arc::new(ApiState {
        db,
        chain_ids: chains.keys().copied().collect(),
    });
    let listener = TcpListener::bind((config.host, config.port))
        .await
        .expect("Could not bind HTTP listener");
    axum::serve(listener, router(api_state))
        .await
        .expect("HTTP server crashed");

    Ok(())
}
