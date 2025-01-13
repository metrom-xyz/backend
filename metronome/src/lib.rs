pub mod amms_registry;
pub mod data_manager;
pub mod db;
pub mod s3;
pub mod specification;
pub mod stablecoins_registry;
pub mod subgraph;
pub mod tasks;
pub mod tx_manager;
pub mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::{
    network::{Ethereum, EthereumWallet, NetworkWallet},
    providers::{fillers::ChainIdFiller, ProviderBuilder},
    signers::local::PrivateKeySigner,
};
use amms_registry::AmmsRegistry;
use futures::stream::{FuturesUnordered, StreamExt};
use futures::FutureExt;
use metrom_commons::{
    clients::get_retryable_http_rpc_client,
    contracts::{Metrom, Multicall3},
    cron_scheduler::CronScheduler,
};
use metrom_resolver_client::ResolverClient;
use stablecoins_registry::StablecoinsRegistry;
use tasks::{
    MeasureParams, SnapshotCampaignsParams, UpdateCampaignsParams, UpdateTokenRatesParams,
};
use tokio::sync::Mutex;
use tx_manager::TransactionsManager;
use types::{AmmConfig, StablecoinConfig};

use crate::{subgraph::BlocksSubgraphClient, types::Config};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient, db::Db, s3::S3Client, subgraph::MetromSubgraphClient,
};

const RESOLVER_TIMEOUT: Duration = Duration::from_secs(20);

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

fn get_stabelcoins_registry(
    stablecoins_config: HashMap<String, StablecoinConfig>,
) -> StablecoinsRegistry {
    let mut registry = StablecoinsRegistry::default();

    for (brand, config) in stablecoins_config.into_iter() {
        let url = config.subgraph_url;
        let protocol = config.protocol;
        registry.add(brand.clone(), protocol, url.clone()).unwrap_or_else(|_| {
            panic!(
                "Could not build stablecoin protocol subgraph client for brand {brand} with protocol {protocol} with URL {url}"
            )
        });
    }

    registry
}

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let amms_registry = Arc::new(get_amms_registry(config.dexes));
    let stablecoins_registry = Arc::new(get_stabelcoins_registry(config.stablecoins));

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

    let rpc_client = get_retryable_http_rpc_client(config.rpc_url.clone())
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let rpc_provider = ProviderBuilder::new().on_client(rpc_client);

    let metrom_contract = Arc::new(Metrom::new(
        config.metrom_contract_address,
        rpc_provider.clone(),
    ));

    let multicall_contract = Arc::new(Multicall3::new(
        config.rates_updater.multicall_address,
        rpc_provider.clone(),
    ));

    let rpc_client = get_retryable_http_rpc_client(config.rpc_url)
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let updater_provider = ProviderBuilder::new()
        .filler(ChainIdFiller::new(Some(config.chain_id as u64)))
        .on_client(rpc_client);

    let updater_wallet = config
        .transactions_manager
        .updater_private_key
        .parse::<PrivateKeySigner>()
        .map(EthereumWallet::new)
        .expect("Could not build updater signer");
    tracing::info!(
        "Submitting update transactions from address {}",
        NetworkWallet::<Ethereum>::default_signer_address(&updater_wallet)
    );

    let blocks_subgraph_client = BlocksSubgraphClient::new(config.subgraphs.blocks)
        .map(Arc::new)
        .expect("Could not build blocks subgraph client");

    let metrom_subgraph_client = MetromSubgraphClient::new(config.subgraphs.metrom)
        .map(Arc::new)
        .expect("Could not build Metrom subgraph client");

    let mut tasks = FuturesUnordered::new();

    let tx_manager = Arc::new(TransactionsManager::new(
        config.chain_id,
        db.clone(),
        updater_provider,
        updater_wallet,
        metrom_contract.clone(),
        config.transactions_manager.force_legacy.unwrap_or(false),
        config
            .transactions_manager
            .max_campaign_updates_per_transaction,
        config.transactions_manager.min_resubmission_time_seconds,
        config.transactions_manager.min_confirmations,
    ));
    tasks.push(
        tx_manager
            .clone()
            .start_background_checker(config.transactions_manager.refresh_schedule)
            .expect("Could not start tx manager background checker"),
    );

    let snapshot_campaigns_task = CronScheduler::new(
        config.snapshot_schedule,
        Arc::new(SnapshotCampaignsParams {
            chain_id: config.chain_id,
            db: db.clone(),
            data_manager_client: data_manager_client.clone(),
            tx_manager: tx_manager.clone(),
        }),
        |_, params| {
            async move {
                if let Err(err) = tasks::snapshot_campaigns(params).await {
                    tracing::error!(
                        "An error occurred while executing a campaigns snapshotting task: {err:?}"
                    )
                }
            }
            .boxed()
        },
    )
    .map(Mutex::new)
    .map(Arc::new)
    .expect("Could not setup cron-scheduled campaigns snapshotting task");

    let update_campaigns_task = CronScheduler::new(
        config.update_schedule,
        Arc::new(UpdateCampaignsParams {
            chain_id: config.chain_id,
            db: db.clone(),
            s3: s3.clone(),
            data_manager_client: data_manager_client.clone(),
            reorg_offset: config.reorg_offset,
            blocks_subgraph_client: blocks_subgraph_client.clone(),
            metrom_subgraph_client: metrom_subgraph_client.clone(),
            amms_registry: amms_registry.clone(),
            stablecoins_registry: stablecoins_registry.clone(),
            resolver: resolver_client.clone(),
        }),
        move |_, params| {
            let snapshot_campaigns_task = snapshot_campaigns_task.clone();
            async move {
                tasks::update_campaigns(params).await;
                if let Err(err) = snapshot_campaigns_task.lock().await.run_if_allowed().await {
                    tracing::error!(
                        "An error occurred while running the campaigns snapshotting task if allowed by the cron expression: {err:?}"
                    )
                }
            }
            .boxed()
        }
    )
    .map(Mutex::new)
    .map(Arc::new)
    .expect("Could not setup cron-scheduled campaigns update task");

    tasks.push(
        CronScheduler::start(
            config.measurements_schedule,
            MeasureParams {
                chain_id: config.chain_id,
                db: db.clone(),
                resolver: resolver_client.clone(),
            },
            move |time, params| {
                let update_campaigns_task = update_campaigns_task.clone();
                async move {
                    if let Err(err) = tasks::measure(time, params).await {
                        tracing::error!(
                            "An error occurred while running a measurements task: {err:?}"
                        )
                    }

                    if let Err(err) = update_campaigns_task.lock().await.run_if_allowed().await {
                        tracing::error!(
                            "An error occurred while running a campaigns update task: {err:?}"
                        )
                    }
                }
                .boxed()
            },
        )
        .expect("Could not start campaigns related tasks"),
    );

    tasks.push(
        CronScheduler::start(
            config.rates_updater.update_schedule,
            UpdateTokenRatesParams {
                chain_id: config.chain_id,
                multicall_contract,
                metrom_contract: metrom_contract.clone(),
                tx_manager: tx_manager.clone(),
                reward_tokens: Arc::new(config.rates_updater.rewards),
                fee_tokens: Arc::new(config.rates_updater.fees),
                resolver: resolver_client,
            },
            |_, params| {
            async move {
                if let Err(err) = tasks::update_token_rates(
                    params,
                )
                .await
                {
                    tracing::error!(
                        "An error occurred while executing a whitelisted reward token rates update task: {err:?}"
                    )
                }
            }
            .boxed()
        }).expect("Could not start campaigns update task")
    );

    while let Some(res) = tasks.next().await {
        tracing::error!("A task unexpectedly stopped, address immediately: {res:?}");
    }
}
