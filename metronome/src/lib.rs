pub mod constants;
pub mod data_manager;
pub mod db;
pub mod protocols_subgraph_registry;
pub mod s3;
pub mod specification;
pub mod tasks;
pub mod tx_manager;
pub mod types;

use std::sync::Arc;

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_client::ResolverClient;
use tasks::StartTasksParams;
use tracing::{error_span, Instrument};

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

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let s3 = Arc::new(S3Client::new(config.s3));

    let mut tasks: FuturesUnordered<_> = config
        .chains
        .into_iter()
        .map(|(id, config)| {
            let chain = config.name.clone();
            tasks::start(StartTasksParams {
                chain_id: id,
                db: db.clone(),
                s3: s3.clone(),
                resolver_client: resolver_client.clone(),
                data_manager_client: data_manager_client.clone(),
                config,
            })
            .instrument(error_span!("chain-tasks", chain))
        })
        .collect();

    while let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
