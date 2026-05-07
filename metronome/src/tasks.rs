mod campaigns;
mod measurements;
mod token_rates;

use campaigns::{
    SnapshotCampaignsParams, UpdateCampaignsParams, snapshot_campaigns, update_campaigns,
};
use futures::{FutureExt, StreamExt, stream::FuturesUnordered};
use measurements::{MeasureParams, measure};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{cron_scheduler::CronScheduler, types::chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use std::sync::Arc;
use token_rates::{UpdateTokenRatesParams, update_token_rates};
use tokio::sync::Mutex;
use tracing::Instrument;

use crate::{
    constants::CHAIN_ADAPTER_TIMEOUT,
    types::config::{ChainConfig, DataSourcesConfig},
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

async fn get_data_sources(
    chain_type: ChainType,
    chain_id: i32,
    data_sources: DataSourcesConfig,
) -> anyhow::Result<DataSourcesRegistry> {
    let mut builder = DataSourcesRegistry::builder();

    builder
        .with_metrom(chain_type, chain_id, data_sources.metrom)
        .await?;

    for (dex, source) in data_sources.dexes.into_iter() {
        builder
            .with_dex(chain_type, chain_id, dex.clone(), source)
            .await?;
    }

    for (brand, source) in data_sources.liquity_v2s.into_iter() {
        builder.with_liquity_v2(chain_type, chain_id, brand, source)?;
    }

    for (brand, source) in data_sources.gmx_v1s.into_iter() {
        builder.with_gmx_v1(chain_type, chain_id, brand, source)?;
    }

    for (brand, source) in data_sources.aave_v3s.into_iter() {
        builder
            .with_aave_v3(chain_type, chain_id, brand, source)
            .await?;
    }

    for (brand, source) in data_sources.bridges.into_iter() {
        builder
            .with_bridge(chain_type, chain_id, brand, source)
            .await?;
    }

    if let Some(source) = data_sources.fungible_assets {
        builder
            .with_fungible_assets(chain_type, chain_id, source)
            .await?;
    }

    for (brand, source) in data_sources.erc4626_vaults.into_iter() {
        builder.with_erc4626_vault(chain_type, chain_id, brand, source)?;
    }

    Ok(builder.build())
}

pub struct StartTasksParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub s3: Arc<S3Client>,
    pub resolver: Arc<ResolverClient>,
    pub data_manager: Arc<DataManagerClient>,
    pub chain_adapter_url: String,
    pub config: ChainConfig,
}

pub async fn start(params: StartTasksParams) -> anyhow::Result<()> {
    let data_sources = Arc::new(
        get_data_sources(
            params.chain_type,
            params.chain_id,
            params.config.data_sources,
        )
        .await?,
    );

    let chain_adapter_client = ChainAdapterClient::new(
        params.chain_id,
        params.chain_adapter_url,
        CHAIN_ADAPTER_TIMEOUT,
    )
    .map(Arc::new)
    .expect("Could not build chain adapter client");

    let snapshot_campaigns_task = CronScheduler::new(
        params.config.schedules.campaign_snapshot,
        Arc::new(SnapshotCampaignsParams {
            chain_type: params.chain_type,
            chain_id: params.chain_id,
            db: params.db.clone(),
            data_manager: params.data_manager.clone(),
            chain_adapter: chain_adapter_client.clone(),
        }),
        |_, params| {
            async move {
                if let Err(err) = snapshot_campaigns(params).await {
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
        params.config.schedules.campaigns_update,
        Arc::new(UpdateCampaignsParams {
            chain_type: params.chain_type,
            chain_id: params.chain_id,
            db: params.db.clone(),
            s3: params.s3.clone(),
            data_manager: params.data_manager.clone(),
            data_sources: data_sources.clone(),
            resolver: params.resolver.clone(),
        }),
        move |_, params| {
            let snapshot_campaigns_task = snapshot_campaigns_task.clone();
            async move {
                update_campaigns(params).await;
                if let Err(err) = snapshot_campaigns_task.lock().await.run_if_allowed().await {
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
            params.config.schedules.measurements,
            MeasureParams {
                chain_type: params.chain_type,
                chain_id: params.chain_id,
                db: params.db.clone(),
                resolver: params.resolver.clone(),
            },
            move |time, params| {
                let update_campaigns_task = update_campaigns_task.clone();
                async move {
                    if let Err(err) = measure(time, params).await {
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
                .in_current_span()
                .boxed()
            },
        )
        .expect("Could not start campaigns related tasks")
        .in_current_span(),
    );

    tasks.push(
        CronScheduler::start(
            params.config.schedules.rates_update,
            UpdateTokenRatesParams {
                chain_type: params.chain_type,
                chain_id: params.chain_id,
                chain_adapter_client: chain_adapter_client.clone(),
                reward_tokens: Arc::new(params.config.whitelisted_tokens.rewards),
                fee_tokens: Arc::new(params.config.whitelisted_tokens.fees),
                resolver: params.resolver.clone(),
            },
            |_, params| {
            async move {
                if let Err(err) = update_token_rates(
                    params,
                )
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
