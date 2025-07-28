mod campaigns;
mod measurements;
mod token_rates;

use campaigns::{
    SnapshotCampaignsParams, UpdateCampaignsParams, snapshot_campaigns, update_campaigns,
};
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use measurements::{MeasureParams, measure};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::cron_scheduler::CronScheduler;
use metrom_resolver_client::ResolverClient;
use std::{collections::HashMap, sync::Arc};
use token_rates::{UpdateTokenRatesParams, update_token_rates};
use tokio::sync::Mutex;
use tracing::Instrument;

use crate::{
    constants::{CHAIN_ADAPTER_TIMEOUT, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    types::config::{ChainConfig, DexConfig},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

#[cfg_attr(test, mockall_double::double)]
use metrom_commons::subgraphs::metrom::MetromSubgraphClient;

fn get_protocols_subgraph_registry(
    dexes_config: HashMap<String, DexConfig>,
    liquity_v2s_config: HashMap<String, String>,
    gmx_v1s_config: HashMap<String, String>,
) -> anyhow::Result<ProtocolsSubgraphRegistry> {
    let mut registry = ProtocolsSubgraphRegistry::default();

    for (dex, dex_config) in dexes_config.into_iter() {
        registry.add_amm(dex.clone(), dex_config.amm, dex_config.subgraph_url)?;
    }

    for (brand, endpoint) in liquity_v2s_config.into_iter() {
        registry.add_liquity_v2(brand, endpoint)?;
    }

    for (brand, endpoint) in gmx_v1s_config.into_iter() {
        registry.add_gmx_v1(brand, endpoint)?;
    }

    Ok(registry)
}

pub struct StartTasksParams {
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub s3: Arc<S3Client>,
    pub resolver_client: Arc<ResolverClient>,
    pub data_manager_client: Arc<DataManagerClient>,
    pub config: ChainConfig,
}

pub async fn start(params: StartTasksParams) -> anyhow::Result<()> {
    let protocols_subgraph_registry = Arc::new(get_protocols_subgraph_registry(
        params.config.dexes,
        params.config.liquity_v2s,
        params.config.gmx_v1s,
    )?);

    let metrom_subgraph_client = MetromSubgraphClient::new(
        params.config.metrom_subgraph_url,
        SUBGRAPH_TIMEOUT,
        SUBGRAPH_MAX_RPS,
        SUBGRAPH_PAGE_SIZE,
    )
    .map(Arc::new)
    .expect("Could not build Metrom subgraph client");

    let chain_adapter_client = ChainAdapterClient::new(
        params.chain_id,
        params.config.chain_adapter_url,
        CHAIN_ADAPTER_TIMEOUT,
    )
    .map(Arc::new)
    .expect("Could not build chain adapter client");

    let snapshot_campaigns_task = CronScheduler::new(
        params.config.snapshot_schedule,
        Arc::new(SnapshotCampaignsParams {
            chain_type: params.config.r#type,
            chain_id: params.chain_id,
            db: params.db.clone(),
            data_manager_client: params.data_manager_client.clone(),
            chain_adapter_client: chain_adapter_client.clone(),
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
            chain_type: params.config.r#type,
            chain_id: params.chain_id,
            db: params.db.clone(),
            s3: params.s3.clone(),
            data_manager_client: params.data_manager_client.clone(),
            metrom_subgraph_client: metrom_subgraph_client.clone(),
            protocols_subgraph_registry: protocols_subgraph_registry.clone(),
            resolver_client: params.resolver_client.clone(),
        }),
        move |_, params| {
            let snapshot_campaigns_task = snapshot_campaigns_task.clone();
            async move {
                update_campaigns(params).in_current_span().await;
                if let Err(err) = snapshot_campaigns_task.lock().await.run_if_allowed().in_current_span().await {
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

    let mut tasks = FuturesUnordered::new();

    tasks.push(
        CronScheduler::start(
            params.config.measurements_schedule,
            MeasureParams {
                chain_type: params.config.r#type,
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
                chain_type: params.config.r#type,
                chain_id: params.chain_id,
                chain_adapter_client: chain_adapter_client.clone(),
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
            .in_current_span()
            .boxed()
        }).expect("Could not start campaigns update task").in_current_span()
    );

    if let Some(res) = tasks.next().await {
        match res {
            Ok(res) => match res {
                Ok(_) => anyhow::bail!("A task stopped"),
                Err(err) => anyhow::bail!("A task errored: {err:?}"),
            },
            Err(err) => anyhow::bail!("A task errored while joining: {err:?}"),
        };
    }

    Ok(())
}
