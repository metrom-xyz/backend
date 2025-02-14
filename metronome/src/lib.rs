pub mod amms_registry;
pub mod constants;
pub mod data_manager;
pub mod db;
pub mod liquity_v2s_registry;
pub mod s3;
pub mod specification;
pub mod subgraph;
pub mod tasks;
pub mod tx_manager;
pub mod types;

use std::{collections::HashMap, sync::Arc};

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_resolver_client::ResolverClient;
use tasks::StartTasksParams;
use tracing::{trace_span, Instrument};

use crate::{
    amms_registry::AmmsRegistry,
    constants::RESOLVER_TIMEOUT,
    liquity_v2s_registry::LiquityV2sRegistry,
    types::config::{AmmConfig, Config},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

fn get_amms_registry(dexes_config: HashMap<String, Vec<AmmConfig>>) -> AmmsRegistry {
    let mut registry = AmmsRegistry::default();

    for (dex, amm_configs) in dexes_config.into_iter() {
        for amm_config in amm_configs.into_iter() {
            let amm = amm_config.amm;
            let url = amm_config.subgraph_url;
            registry.add(dex.clone(), amm, url.clone(), amm_config.staking_contracts).unwrap_or_else(|_| {
                panic!(
                    "Could not build AMM subgraph client for dex {dex} using AMM {amm} with URL {url}"
                )
            });
        }
    }

    registry
}

fn get_liquity_v2s_registry(liquity_v2s_config: HashMap<String, String>) -> LiquityV2sRegistry {
    let mut registry = LiquityV2sRegistry::default();

    for (brand, subgraph_url) in liquity_v2s_config.into_iter() {
        registry
            .add(brand.clone(), subgraph_url.clone())
            .unwrap_or_else(|_| {
                panic!(
                    "Could not build Liquity v2 subgraph client for brand {brand} with URL {subgraph_url}"
                )
            });
    }

    registry
}

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let data_manager_client =
        DataManagerClient::new(config.data_manager.endpoint, config.data_manager.jwt)
            .in_current_span()
            .await
            .map(Arc::new)
            .expect("Could not get data manager client");

    let resolver_client = ResolverClient::new(config.resolver_endpoint, RESOLVER_TIMEOUT)
        .map(Arc::new)
        .expect("Could not instantiate resolver client");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .in_current_span()
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let s3 = Arc::new(S3Client::new(config.s3));

    let mut tasks: FuturesUnordered<_> = config
        .chains
        .into_iter()
        .map(|(id, config)| {
            let chain_name = config.name.clone();
            tasks::start(StartTasksParams {
                chain_id: id,
                db: db.clone(),
                s3: s3.clone(),
                resolver_client: resolver_client.clone(),
                data_manager_client: data_manager_client.clone(),
                config,
            })
            .instrument(trace_span!("chain", chain_name))
        })
        .collect();

    while let Some(res) = tasks.next().in_current_span().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
