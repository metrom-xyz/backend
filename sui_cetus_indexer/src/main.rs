use std::{sync::Arc, time::Duration};

use anyhow::Result;
use diesel_migrations::{EmbeddedMigrations, embed_migrations};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_sui_indexer_sdk::{graphql::SuiGraphqlClient, indexer::build_db};
use tokio::net::TcpListener;

use crate::{
    api::{ApiState, router},
    config::Config,
    db::Db,
    resolver::OwnerResolver,
    supervisor::{Shared, Supervisor},
};

mod api;
mod bootstrap;
mod config;
mod db;
mod farms;
mod gql;
mod move_events;
mod owners;
mod processor;
mod resolver;
mod supervisor;

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../db/sui-cetus-indexer/migrations");

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);
const GRAPHQL_TIMEOUT: Duration = Duration::from_secs(30);

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db_pool = build_db(&config.db)
        .await
        .expect("Could not connect to the database");
    db_pool
        .run_migrations(Some(&MIGRATIONS))
        .await
        .expect("Could not run migrations");
    let db = Db::new(db_pool);
    let client = Arc::new(
        SuiGraphqlClient::new(config.graphql_url, GRAPHQL_TIMEOUT, config.graphql_max_rps)
            .expect("Could not build Sui GraphQL client"),
    );
    let chain_adapter = ChainAdapterClient::new(
        config.chain_id,
        config.chain_adapter_url,
        CHAIN_ADAPTER_TIMEOUT,
    )
    .expect("Could not build chain adapter client");

    let shared = Arc::new(Shared::default());
    let supervisor = Supervisor::new(
        config.chain_id,
        config.cetus_package_id,
        config.cetus_upgrade_package_ids,
        config.cetus_farms_package_id,
        db.clone(),
        client.clone(),
        chain_adapter,
        config.db,
        config.remote_store_url,
        config.rpc_api_url,
        Duration::from_secs(config.reconcile_interval_seconds),
        Duration::from_secs(config.activation_lead_seconds),
        Duration::from_secs(config.campaign_cooldown_seconds),
        shared,
    );
    let resolver = OwnerResolver::new(
        config.chain_id,
        config.cetus_farms_package_id,
        db.clone(),
        client,
        Duration::from_secs(config.owner_refresh_interval_seconds),
        Duration::from_secs(config.activation_lead_seconds),
        Duration::from_secs(config.campaign_cooldown_seconds),
    );

    let api_state = Arc::new(ApiState { db });
    let listener = TcpListener::bind((config.host, config.port))
        .await
        .expect("Could not bind HTTP listener");
    tracing::info!("HTTP server listening on {}:{}", config.host, config.port);

    tokio::select! {
        res = supervisor.run() => res?,
        res = resolver.run() => res?,
        res = axum::serve(listener, router(api_state)) => res.map_err(anyhow::Error::from)?,
        _ = tokio::signal::ctrl_c() => tracing::info!("Received Ctrl-C, shutting down"),
    }

    Ok(())
}
