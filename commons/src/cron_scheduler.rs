use std::{pin::Pin, sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use cron::Schedule;
use futures::Future;
use thiserror::Error;
use tokio::{task::JoinHandle, time::sleep};
use tracing::Instrument;

#[derive(Error, Debug)]
pub enum StartTaskError {
    #[error("Could not build schedule from cron expression")]
    Schedule(#[source] cron::error::Error),
}

#[derive(Error, Debug)]
pub enum TaskError {
    #[error("Could not get upcoming execution time from schedule")]
    Upcoming,
}

#[derive(Error, Debug)]
pub enum RunIfAllowedError {
    #[error("Could not get next execution time after {0} from schedule")]
    NextTime(DateTime<Utc>),
}

pub struct CronScheduler<F, P>
where
    P: Send + Sync + 'static,
    F: FnMut(DateTime<Utc>, Arc<P>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static,
{
    schedule: Schedule,
    last_executed: DateTime<Utc>,
    params: Arc<P>,
    task: F,
}

impl<F, P> CronScheduler<F, P>
where
    P: Send + Sync + 'static,
    F: FnMut(DateTime<Utc>, Arc<P>) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static,
{
    pub fn start(
        cron_expression: String,
        params: P,
        mut task: F,
    ) -> Result<JoinHandle<Result<(), TaskError>>, StartTaskError> {
        let schedule = cron_expression
            .parse::<Schedule>()
            .map_err(StartTaskError::Schedule)?;

        Ok(tokio::spawn(
            async move {
                let params = Arc::new(params);
                let mut last_execution_time = None;
                loop {
                    let execution_time = if let Some(last_execution_time) = last_execution_time {
                        schedule.after(&last_execution_time)
                    } else {
                        schedule.upcoming(Utc)
                    }
                    .next()
                    .ok_or(TaskError::Upcoming)?;
                    let wait_millis = execution_time
                        .signed_duration_since(Utc::now())
                        .num_milliseconds();
                    if wait_millis > 0 {
                        sleep(Duration::from_millis(wait_millis as u64)).await;
                    }
                    task(execution_time, params.clone()).in_current_span().await;
                    last_execution_time = Some(execution_time);
                }
            }
            .in_current_span(),
        ))
    }

    pub fn new(
        cron_expression: String,
        params: Arc<P>,
        task: F,
    ) -> Result<Self, cron::error::Error> {
        Ok(Self {
            schedule: cron_expression.parse::<Schedule>()?,
            last_executed: Utc::now(),
            params,
            task,
        })
    }

    pub async fn run_if_allowed(&mut self) -> Result<(), RunIfAllowedError> {
        let now = Utc::now();

        let execution_time = self
            .schedule
            .after(&self.last_executed)
            .next()
            .ok_or(RunIfAllowedError::NextTime(self.last_executed))?;
        if execution_time <= now {
            (self.task)(execution_time, self.params.clone())
                .in_current_span()
                .await;
            self.last_executed = execution_time;
        }

        Ok(())
    }
}
