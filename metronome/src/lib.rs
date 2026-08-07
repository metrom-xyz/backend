pub mod constants;
pub mod data_manager;
pub mod db;
pub mod s3;
pub mod specification;
pub mod tasks;
pub mod types;
pub mod utils;

use std::sync::Arc;

use metrom_resolver_client::ResolverClient;
use tasks::StartTasksParams;
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{constants::RESOLVER_TIMEOUT, types::config::Config};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let data_manager_client =
        DataManagerClient::new(config.data_manager.endpoint, config.data_manager.jwt)
            .await
            .map(Arc::new)
            .expect("Could not get data manager client");

    let resolver_client = ResolverClient::new(config.resolver_endpoint, RESOLVER_TIMEOUT)
        .map(Arc::new)
        .expect("Could not instantiate resolver client");

    let db = Db::connect(
        config.db.connection_string,
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .map(Arc::new)
        .expect("Could not connect to the database");

    let s3 = Arc::new(S3Client::new(config.s3));

    let mut tasks = JoinSet::new();

    for (chain_type, chains) in config.chains.into_iter() {
        for (id, chain_config) in chains.configs.into_iter() {
            let chain = chain_config.name.clone();
            tasks.spawn(
                tasks::start(StartTasksParams {
                    chain_type,
                    chain_id: id,
                    db: db.clone(),
                    s3: s3.clone(),
                    resolver: resolver_client.clone(),
                    data_manager: data_manager_client.clone(),
                    chain_adapter_url: chains.chain_adapter_url.clone(),
                    config: chain_config,
                })
                .instrument(error_span!("chain-tasks", chain)),
            );
        }
    }

    while let Some(res) = tasks.join_next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
