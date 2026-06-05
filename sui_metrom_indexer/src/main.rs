use std::{path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use diesel_migrations::{EmbeddedMigrations, embed_migrations};
use metrom_chain_adapter_client::ChainAdapterClient;
use sui_indexer_alt_framework::{
    IndexerArgs,
    cluster::IndexerCluster,
    ingestion::{ClientArgs, IngestionConfig, ingestion_client::IngestionClientArgs},
    pipeline::sequential::SequentialConfig, postgres::DbArgs,
};
use url::Url;

use crate::{config::Config, metrom::MetromHandler};

mod config;
mod metrom;
mod move_events;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("../db/sui-metrom-indexer/migrations");

#[tokio::main]
async fn main() -> Result<()> {
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let database_url: Url = config
        .db
        .connection_string
        .parse()
        .context("Could not parse database connection string")?;

    let chain_adapter_client = ChainAdapterClient::new(
        config.chain_id,
        config.chain_adapter_url.clone(),
        CHAIN_ADAPTER_TIMEOUT,
    )
    .context("Could not build chain adapter client")?;

    let client_args = ClientArgs {
        ingestion: IngestionClientArgs {
            remote_store_url: config
                .remote_store_url
                .as_deref()
                .map(Url::parse)
                .transpose()
                .context("Could not parse remote store URL")?,
            rpc_api_url: config
                .rpc_api_url
                .as_deref()
                .map(Url::parse)
                .transpose()
                .context("Could not parse RPC endpoint")?,
            ..Default::default()
        },
        ..Default::default()
    };

    let indexer_args = IndexerArgs {
        first_checkpoint: config.start_checkpoint,
        ..Default::default()
    };

    let mut db_args = DbArgs::default();
    if let Some(pool_size) = config.db.pool_size {
        db_args.db_connection_pool_size = pool_size;
    }
    if let Some(ca_certificate_path) = &config.db.ca_certificate_path {
        db_args.tls_ca_cert_path = Some(PathBuf::from(ca_certificate_path));
        db_args.tls_verify_cert = true;
    }

    let mut cluster = IndexerCluster::builder()
        .with_database_url(database_url)
        .with_db_args(db_args)
        .with_indexer_args(indexer_args)
        .with_client_args(client_args)
        .with_ingestion_config(IngestionConfig::default())
        .with_migrations(&MIGRATIONS)
        .build()
        .await
        .context("Could not build indexer cluster")?;

    cluster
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

    cluster
        .run()
        .await
        .context("Could not run indexer cluster")?
        .join()
        .await?;

    Ok(())
}
