mod refresh_apr_data;

use std::sync::Arc;

use futures::FutureExt;
use metrom_commons::cron_scheduler::CronScheduler;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::Db,
    tasks::refresh_apr_data::{RefreshAprDataParams, refresh_apr_data},
    types::SchedulesConfig,
};

pub async fn start(schedules: SchedulesConfig, db: Arc<Db>, resolver: Arc<ResolverClient>) {
    CronScheduler::new(
        schedules.refresh_apr_data,
        Arc::new(RefreshAprDataParams {
            db: db.clone(),
            resolver: resolver.clone(),
        }),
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
    .expect("Could not setup cron-scheduled APR data refresh task");
}
