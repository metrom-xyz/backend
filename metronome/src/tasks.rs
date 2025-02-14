mod campaigns;
mod measurements;
mod token_rates;

use alloy::{
    network::{Ethereum, EthereumWallet, NetworkWallet},
    providers::{fillers::ChainIdFiller, ProviderBuilder},
    signers::local::PrivateKeySigner,
};
use campaigns::{
    snapshot_campaigns, update_campaigns, SnapshotCampaignsParams, UpdateCampaignsParams,
};
use futures::{stream::FuturesUnordered, FutureExt, StreamExt};
use measurements::{measure, MeasureParams};
use metrom_commons::{
    clients::get_retryable_http_rpc_client,
    contracts::{Metrom, Multicall3},
    cron_scheduler::{CronScheduler, TaskError},
};
use metrom_resolver_client::ResolverClient;
use std::sync::Arc;
use thiserror::Error;
use token_rates::{update_token_rates, UpdateTokenRatesParams};
use tokio::{sync::Mutex, task::JoinError};
use tracing::Instrument;

use crate::{
    get_amms_registry, get_liquity_v2s_registry, subgraph::BlocksSubgraphClient,
    tx_manager::TransactionsManager, types::config::ChainConfig,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient, db::Db, s3::S3Client, subgraph::MetromSubgraphClient,
};

pub struct StartTasksParams {
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub s3: Arc<S3Client>,
    pub resolver_client: Arc<ResolverClient>,
    pub data_manager_client: Arc<DataManagerClient>,
    pub config: ChainConfig,
}

#[derive(Error, Debug)]
pub enum StartTasksError {
    #[error("A task stopped")]
    Stopped,
    #[error("A task errored while joining")]
    Join(#[source] JoinError),
    #[error("A task errored")]
    Errored(#[source] TaskError),
}

pub async fn start(params: StartTasksParams) -> Result<(), StartTasksError> {
    let amms_registry = Arc::new(get_amms_registry(params.config.dexes));
    let liquity_v2s_registry = Arc::new(get_liquity_v2s_registry(params.config.liquity_v2s));

    let rpc_client = get_retryable_http_rpc_client(params.config.rpc_url.clone())
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let rpc_provider = ProviderBuilder::new().on_client(rpc_client);

    let metrom_contract = Arc::new(Metrom::new(
        params.config.metrom_contract_address,
        rpc_provider.clone(),
    ));

    let multicall_contract = Arc::new(Multicall3::new(
        params.config.rates_updater.multicall_address,
        rpc_provider.clone(),
    ));

    let rpc_client = get_retryable_http_rpc_client(params.config.rpc_url)
        .unwrap_or_else(|err| panic!("Could not build retryable RPC client: {err:?}"));
    let updater_provider = ProviderBuilder::new()
        .filler(ChainIdFiller::new(Some(params.chain_id as u64)))
        .on_client(rpc_client);

    let updater_wallet = params
        .config
        .transactions_manager
        .updater_private_key
        .parse::<PrivateKeySigner>()
        .map(EthereumWallet::new)
        .expect("Could not build updater signer");
    tracing::info!(
        "Submitting update transactions from address {}",
        NetworkWallet::<Ethereum>::default_signer_address(&updater_wallet)
    );

    let blocks_subgraph_client = BlocksSubgraphClient::new(params.config.subgraphs.blocks)
        .map(Arc::new)
        .expect("Could not build blocks subgraph client");

    let metrom_subgraph_client = MetromSubgraphClient::new(params.config.subgraphs.metrom)
        .map(Arc::new)
        .expect("Could not build Metrom subgraph client");

    let tx_manager = Arc::new(TransactionsManager::new(
        params.chain_id,
        params.db.clone(),
        updater_provider,
        updater_wallet,
        metrom_contract.clone(),
        params
            .config
            .transactions_manager
            .force_legacy
            .unwrap_or(false),
        params
            .config
            .transactions_manager
            .max_campaign_updates_per_transaction,
        params
            .config
            .transactions_manager
            .min_resubmission_time_seconds,
        params.config.transactions_manager.min_confirmations,
    ));

    let mut tasks = FuturesUnordered::new();

    tasks.push(
        tx_manager
            .clone()
            .start_background_checker(params.config.transactions_manager.refresh_schedule)
            .expect("Could not start tx manager background checker")
            .in_current_span(),
    );

    let snapshot_campaigns_task = CronScheduler::new(
        params.config.snapshot_schedule,
        Arc::new(SnapshotCampaignsParams {
            chain_id: params.chain_id,
            db: params.db.clone(),
            data_manager_client: params.data_manager_client.clone(),
            tx_manager: tx_manager.clone(),
        }),
        |_, params| {
            async move {
                if let Err(err) = snapshot_campaigns(params).in_current_span().await {
                    tracing::error!(
                        "An error occurred while executing a campaigns snapshotting task: {err:?}"
                    )
                }
            }
            .in_current_span()
            .boxed()
        },
    )
    .map(Mutex::new)
    .map(Arc::new)
    .expect("Could not setup cron-scheduled campaigns snapshotting task");

    let update_campaigns_task = CronScheduler::new(
        params.config.update_schedule,
        Arc::new(UpdateCampaignsParams {
            chain_id: params.chain_id,
            db: params.db.clone(),
            s3: params.s3.clone(),
            data_manager_client: params.data_manager_client.clone(),
            reorg_offset: params.config.reorg_offset,
            blocks_subgraph_client: blocks_subgraph_client.clone(),
            metrom_subgraph_client: metrom_subgraph_client.clone(),
            amms_registry: amms_registry.clone(),
            liquity_v2s_registry:liquity_v2s_registry.clone(),
            resolver: params.resolver_client.clone(),
        }),
        move |_, params| {
            let snapshot_campaigns_task = snapshot_campaigns_task.clone();
            async move {
                update_campaigns(params).in_current_span().await;
                if let Err(err) = snapshot_campaigns_task.lock().in_current_span().await.run_if_allowed().in_current_span().await {
                    tracing::error!(
                        "An error occurred while running the campaigns snapshotting task if allowed by the cron expression: {err:?}"
                    )
                }
            }
            .in_current_span()
            .boxed()
        }
    )
    .map(Mutex::new)
    .map(Arc::new)
    .expect("Could not setup cron-scheduled campaigns update task");

    tasks.push(
        CronScheduler::start(
            params.config.measurements_schedule,
            MeasureParams {
                chain_id: params.chain_id,
                db: params.db.clone(),
                resolver: params.resolver_client.clone(),
            },
            move |time, params| {
                let update_campaigns_task = update_campaigns_task.clone();
                async move {
                    if let Err(err) = measure(time, params).in_current_span().await {
                        tracing::error!(
                            "An error occurred while running a measurements task: {err:?}"
                        )
                    }

                    if let Err(err) = update_campaigns_task
                        .lock()
                        .await
                        .run_if_allowed()
                        .in_current_span()
                        .await
                    {
                        tracing::error!(
                            "An error occurred while running a campaigns update task: {err:?}"
                        )
                    }
                }
                .in_current_span()
                .boxed()
            },
        )
        .expect("Could not start campaigns related tasks")
        .in_current_span(),
    );

    tasks.push(
        CronScheduler::start(
            params.config.rates_updater.update_schedule,
            UpdateTokenRatesParams {
                chain_id: params.chain_id,
                multicall_contract,
                metrom_contract: metrom_contract.clone(),
                tx_manager: tx_manager.clone(),
                reward_tokens: Arc::new(params.config.rates_updater.rewards),
                fee_tokens: Arc::new(params.config.rates_updater.fees),
                resolver: params.resolver_client.clone(),
            },
            |_, params| {
            async move {
                if let Err(err) = update_token_rates(
                    params,
                ).in_current_span()
                .await
                {
                    tracing::error!(
                        "An error occurred while executing a whitelisted reward token rates update task: {err:?}"
                    )
                }
            }
            .boxed()
        }).expect("Could not start campaigns update task").in_current_span()
    );

    if let Some(res) = tasks.next().in_current_span().await {
        return Err(match res {
            Ok(res) => match res {
                Ok(_) => StartTasksError::Stopped,
                Err(err) => StartTasksError::Errored(err),
            },
            Err(err) => StartTasksError::Join(err),
        });
    }

    Ok(())
}
