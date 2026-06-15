mod classify_protocols;
mod refresh_api_data;

use std::sync::Arc;

use futures::FutureExt;
use metrom_commons::cron_scheduler::CronScheduler;
use metrom_resolver_client::ResolverClient;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    db::Db,
    tasks::{
        classify_protocols::{ClassifyProtocolsParams, classify_protocols},
        refresh_api_data::{RefreshApiDataParams, refresh_api_data},
    },
    types::config::SchedulesConfig,
};

pub async fn start(
    schedules: SchedulesConfig,
    db: Arc<Db>,
    resolver: Arc<ResolverClient>,
) -> anyhow::Result<()> {
    let mut tasks = JoinSet::new();

    tasks.spawn(
        CronScheduler::start(
            schedules.refresh_api_data,
            RefreshApiDataParams {
                db: db.clone(),
                resolver: resolver.clone(),
            },
            |_, params| {
                async move {
                    if let Err(err) = refresh_api_data(params).await {
                        tracing::error!(
                            "An error occurred while executing an API data refresh task: {err:?}"
                        )
                    }
                }
                .in_current_span()
                .boxed()
            },
        )
        .expect("Could not setup cron-scheduled API data refresh task")
        .in_current_span(),
    );

    tasks.spawn(
        CronScheduler::start(
            schedules.classify_protocols,
            ClassifyProtocolsParams {
                db: db.clone(),
                resolver: resolver.clone(),
            },
            |_, params| {
                async move {
                    if let Err(err) = classify_protocols(params).await {
                        tracing::error!(
                            "An error occurred while executing a protocol classification task: {err:?}"
                        )
                    }
                }
                .in_current_span()
                .boxed()
            },
        )
        .expect("Could not setup cron-scheduled protocol classification task")
        .in_current_span(),
    );

    if let Some(res) = tasks.join_next().await {
        anyhow::bail!("A task stopped: {res:?}");
    }

    Ok(())
}
