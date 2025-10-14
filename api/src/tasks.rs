mod refresh_apr_data;

use std::sync::Arc;

use futures::FutureExt;
use metrom_commons::cron_scheduler::CronScheduler;
use metrom_resolver_client::ResolverClient;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    db::Db,
    tasks::refresh_apr_data::{RefreshAprDataParams, refresh_apr_data},
    types::SchedulesConfig,
};

pub async fn start(
    schedules: SchedulesConfig,
    db: Arc<Db>,
    resolver: Arc<ResolverClient>,
) -> anyhow::Result<()> {
    let mut tasks = JoinSet::new();

    tasks.spawn(
        CronScheduler::start(
            schedules.refresh_apr_data,
            RefreshAprDataParams {
                db: db.clone(),
                resolver: resolver.clone(),
            },
            |_, params| {
                async move {
                    if let Err(err) = refresh_apr_data(params).await {
                        tracing::error!(
                            "An error occurred while executing an APR data refresh task: {err:?}"
                        )
                    }
                }
                .in_current_span()
                .boxed()
            },
        )
        .expect("Could not setup cron-scheduled APR data refresh task")
        .in_current_span(),
    );

    if let Some(res) = tasks.join_next().await {
        anyhow::bail!("A task stopped: {res:?}");
    }

    Ok(())
}
