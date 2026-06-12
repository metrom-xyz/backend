mod api;
mod bootstrap;
mod db;
mod processor;
mod resolver;
mod supervisor;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_solana_indexer_sdk::utils::build_rate_limiter;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_commitment_config::CommitmentConfig;
use tokio::net::TcpListener;

use crate::{
    api::{ApiState, router},
    db::Db,
    resolver::{ChainRpc, OwnerResolver},
    supervisor::{ChainState, Supervisor},
    types::Config,
};

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(
        config.db.connection_string,
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .expect("Could not connect to the database");

    let mut chains = HashMap::with_capacity(config.chains.len());
    let mut resolver_chains = HashMap::with_capacity(config.chains.len());
    for (chain_id, chain_config) in config.chains {
        let chain_adapter_client = ChainAdapterClient::new(
            chain_id,
            config.chain_adapter_url.clone(),
            CHAIN_ADAPTER_TIMEOUT,
        )
        .with_context(|| {
            format!("Could not instantiate chain adapter client for chain with id {chain_id}")
        })?;

        let reads_rpc = Arc::new(RpcClient::new_with_commitment(
            chain_config.rpc.bootstrap.url,
            CommitmentConfig::finalized(),
        ));
        let reads_limiter = build_rate_limiter(chain_config.rpc.bootstrap.max_rps);

        let datasource_rpc = Arc::new(RpcClient::new_with_commitment(
            chain_config.rpc.datasource.url,
            CommitmentConfig::finalized(),
        ));
        let datasource_limiter = build_rate_limiter(chain_config.rpc.datasource.max_rps);

        resolver_chains.insert(
            chain_id,
            ChainRpc {
                rpc: reads_rpc.clone(),
                rate_limiter: reads_limiter.clone(),
            },
        );
        chains.insert(
            chain_id,
            ChainState {
                datasource_rpc,
                datasource_limiter,
                datasource_poll_interval: std::time::Duration::from_secs(
                    chain_config.poll_interval_seconds,
                ),
                reads_rpc,
                reads_limiter,
                chain_adapter_client,
            },
        );
    }

    tracing::info!(
        chains = chains.len(),
        "Connected to database, starting supervisor"
    );
    let supervisor = Supervisor::new(
        db.clone(),
        chains,
        config.pool_poll_interval_seconds,
        config.campaign_cooldown_seconds,
        config.index_lead_seconds,
    );
    tokio::spawn(async move {
        if let Err(err) = supervisor.run().await {
            panic!("Supervisor errored: {err:?}");
        }
    });

    let resolver = OwnerResolver::new(
        db.clone(),
        resolver_chains,
        config.owner_refresh_interval_seconds,
    );
    tokio::spawn(async move {
        if let Err(err) = resolver.run().await {
            panic!("Owner resolver errored: {err:?}");
        }
    });

    let api_state = Arc::new(ApiState { db });
    let listener = TcpListener::bind((config.host, config.port))
        .await
        .expect("Could not bind HTTP listener");
    tracing::info!(host = %config.host, port = config.port, "HTTP server listening");
    tokio::select! {
        res = axum::serve(listener, router(api_state)) => {
            res.expect("HTTP server crashed");
        }
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("Received Ctrl-C, shutting down");
            std::process::exit(0);
        }
    }

    Ok(())
}
