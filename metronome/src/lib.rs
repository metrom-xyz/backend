pub mod data_manager;
pub mod db;
pub mod s3;
pub mod specification;
pub mod subgraph;
pub mod tasks;
pub mod tx_manager;
pub mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::{
    network::{Ethereum, EthereumWallet, NetworkWallet},
    providers::{
        fillers::{ChainIdFiller, GasFiller},
        ProviderBuilder,
    },
    signers::local::PrivateKeySigner,
};
use futures::stream::{FuturesUnordered, StreamExt};
use futures::FutureExt;
use metrom_commons::{
    clients::get_retryable_http_rpc_client,
    contracts::{Metrom, Multicall3},
    cron_scheduler::CronScheduler,
};
use metrom_resolver_client::ResolverClient;
use tasks::{
    SnapshotCampaignsParams, UpdateCampaignsParams, UpdateWhitelistedRewardTokenRatesParams,
};
use tokio::sync::Mutex;
use tx_manager::TransactionsManager;

use crate::{
    subgraph::{AmmSubgraphClient, BlocksSubgraphClient},
    types::config::Config,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient, db::Db, s3::S3Client, subgraph::MetromSubgraphClient,
};

const RESOLVER_TIMEOUT: Duration = Duration::from_secs(5);

fn get_amm_subgraph_clients(
    config: HashMap<String, String>,
) -> HashMap<String, Arc<AmmSubgraphClient>> {
    let mut amm_subgraph_clients = HashMap::with_capacity(config.len());

    for (amm, url) in config.into_iter() {
        let client = AmmSubgraphClient::new(url.clone())
            .map(Arc::new)
            .unwrap_or_else(|_| {
                panic!("Could not build AMM subgraph client for {amm} with URL {url}")
            });
        amm_subgraph_clients.insert(amm, client);
    }

    amm_subgraph_clients
}

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let amm_subgraph_clients = Arc::new(get_amm_subgraph_clients(config.metronome.subgraphs.amms));

    let data_manager_client =
        DataManagerClient::new(config.data_manager.endpoint, config.data_manager.jwt)
            .await
            .map(Arc::new)
            .expect("Could not get data manager client");

    let resolver_client = ResolverClient::new(config.resolver.endpoint, RESOLVER_TIMEOUT)
        .map(Arc::new)
        .expect("Could not instantiate resolver client");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not connect to the database");

    let s3 = Arc::new(S3Client::new(config.s3));

    let rpc_client = get_retryable_http_rpc_client(config.metronome.rpc_url.clone())
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let rpc_provider = ProviderBuilder::new().on_client(rpc_client);

    let metrom_contract = Arc::new(Metrom::new(
        config.metronome.metrom_contract_address,
        rpc_provider.clone(),
    ));

    let multicall_contract = Arc::new(Multicall3::new(
        config.metronome.whitelisted_rewards.multicall_address,
        rpc_provider.clone(),
    ));

    let rpc_client = get_retryable_http_rpc_client(config.metronome.rpc_url)
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let updater_provider = ProviderBuilder::new()
        .filler(GasFiller)
        .filler(ChainIdFiller::new(Some(config.metronome.chain_id as u64)))
        .on_client(rpc_client);

    let updater_wallet = config
        .metronome
        .transactions_manager
        .updater_private_key
        .parse::<PrivateKeySigner>()
        .map(EthereumWallet::new)
        .expect("Could not build updater signer");
    tracing::info!(
        "Submitting update transactions from address {}",
        NetworkWallet::<Ethereum>::default_signer_address(&updater_wallet)
    );

    let blocks_subgraph_client = BlocksSubgraphClient::new(config.metronome.subgraphs.blocks)
        .map(Arc::new)
        .expect("Could not build blocks subgraph client");

    let metrom_subgraph_client = MetromSubgraphClient::new(config.metronome.subgraphs.metrom)
        .map(Arc::new)
        .expect("Could not build Metrom subgraph client");

    let mut tasks = FuturesUnordered::new();

    let tx_manager = Arc::new(TransactionsManager::new(
        config.metronome.chain_id,
        db.clone(),
        updater_provider,
        updater_wallet,
        metrom_contract.clone(),
        config
            .metronome
            .transactions_manager
            .force_legacy
            .unwrap_or(false),
        config
            .metronome
            .transactions_manager
            .max_campaign_updates_per_transaction,
        config
            .metronome
            .transactions_manager
            .min_resubmission_time_seconds,
        config.metronome.transactions_manager.min_confirmations,
    ));
    tasks.push(
        tx_manager
            .clone()
            .start_background_checker(config.metronome.transactions_manager.refresh_schedule)
            .expect("Could not start tx manager background checker"),
    );

    let snapshot_campaigns_task = CronScheduler::new(
        config.metronome.snapshot_schedule,
        Arc::new(SnapshotCampaignsParams {
            chain_id: config.metronome.chain_id,
            db: db.clone(),
            data_manager_client: data_manager_client.clone(),
            tx_manager: tx_manager.clone(),
        }),
        |execution_time, params| {
            async move {
                if let Err(err) =
                    tasks::snapshot_campaigns(execution_time.naive_utc(), params).await
                {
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

    tasks.push(
        CronScheduler::start(
            config.metronome.update_schedule,
            UpdateCampaignsParams {
                chain_id: config.metronome.chain_id,
                minimum_usd_tvl: config.metronome.minimum_usd_tvl,
                db: db.clone(),
                s3: s3.clone(),
                data_manager_client: data_manager_client.clone(),
                reorg_offset: config.metronome.reorg_offset,
                blocks_subgraph_client: blocks_subgraph_client.clone(),
                metrom_subgraph_client: metrom_subgraph_client.clone(),
                amm_subgraph_clients: amm_subgraph_clients.clone(),
                resolver: resolver_client.clone(),
            },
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
        ).expect("Could not start campaigns update task")
    );

    tasks.push(
        CronScheduler::start(
            config.metronome.whitelisted_rewards.update_schedule,
            UpdateWhitelistedRewardTokenRatesParams {
                chain_id: config.metronome.chain_id,
                multicall_contract,
                metrom_contract: metrom_contract.clone(),
                tx_manager: tx_manager.clone(),
                whitelisted_reward_tokens: Arc::new(config.metronome.whitelisted_rewards.tokens),
                resolver: resolver_client,
            },
            |_, params| {
            async move {
                if let Err(err) = tasks::update_whitelisted_reward_token_rates(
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
