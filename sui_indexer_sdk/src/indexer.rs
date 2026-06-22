use std::path::PathBuf;

use anyhow::{Context, Result};
use diesel_migrations::EmbeddedMigrations;
use prometheus::Registry;
use sui_indexer_alt_framework::{
    Indexer, IndexerArgs,
    ingestion::{ClientArgs, IngestionConfig, ingestion_client::IngestionClientArgs},
    postgres::{Db, DbArgs},
};
use url::Url;

use crate::config::DbConfig;

pub struct IndexerConfig<'a> {
    pub db: &'a DbConfig,
    pub remote_store_url: Option<&'a str>,
    pub rpc_api_url: Option<&'a str>,
    pub start_checkpoint: Option<u64>,
}

fn database_url_and_args(config: &DbConfig) -> Result<(Url, DbArgs)> {
    let database_url: Url = config
        .connection_string
        .parse()
        .context("Could not parse database connection string")?;

    let mut db_args = DbArgs::default();
    if let Some(pool_size) = config.pool_size {
        db_args.db_connection_pool_size = pool_size;
    }
    if let Some(ca_certificate_path) = &config.ca_certificate_path {
        db_args.tls_ca_cert_path = Some(PathBuf::from(ca_certificate_path));
        db_args.tls_verify_cert = true;
    }

    Ok((database_url, db_args))
}

pub async fn build_db(config: &DbConfig) -> Result<Db> {
    let (database_url, db_args) = database_url_and_args(config)?;
    Db::for_write(database_url, db_args)
        .await
        .context("Could not build database connection pool")
}

pub async fn build_indexer(
    config: IndexerConfig<'_>,
    migrations: &'static EmbeddedMigrations,
) -> Result<Indexer<Db>> {
    let (database_url, db_args) = database_url_and_args(config.db)?;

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

    Indexer::<Db>::new_from_pg(
        database_url,
        db_args,
        indexer_args,
        client_args,
        IngestionConfig::default(),
        Some(migrations),
        None,
        &Registry::new(),
    )
    .await
    .context("Could not build indexer")
}
