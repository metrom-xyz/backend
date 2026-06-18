use std::path::PathBuf;

use anyhow::{Context, Result};
use diesel_migrations::EmbeddedMigrations;
use sui_indexer_alt_framework::{
    IndexerArgs,
    cluster::IndexerCluster,
    ingestion::{ClientArgs, IngestionConfig, ingestion_client::IngestionClientArgs},
    postgres::DbArgs,
};
use url::Url;

use crate::config::DbConfig;

pub struct ClusterConfig<'a> {
    pub db: &'a DbConfig,
    pub remote_store_url: Option<&'a str>,
    pub rpc_api_url: Option<&'a str>,
    pub start_checkpoint: Option<u64>,
}

pub async fn build_cluster(
    config: ClusterConfig<'_>,
    migrations: &'static EmbeddedMigrations,
) -> Result<IndexerCluster> {
    let database_url: Url = config
        .db
        .connection_string
        .parse()
        .context("Could not parse database connection string")?;

    let client_args = ClientArgs {
        ingestion: IngestionClientArgs {
            remote_store_url: config
                .remote_store_url
                .map(Url::parse)
                .transpose()
                .context("Could not parse remote store URL")?,
            rpc_api_url: config
                .rpc_api_url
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

    IndexerCluster::builder()
        .with_database_url(database_url)
        .with_db_args(db_args)
        .with_indexer_args(indexer_args)
        .with_client_args(client_args)
        .with_ingestion_config(IngestionConfig::default())
        .with_migrations(migrations)
        .build()
        .await
        .context("Could not build indexer cluster")
}
