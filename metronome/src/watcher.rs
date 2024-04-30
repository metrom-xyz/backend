mod index;
mod snapshot;
mod update;

#[cfg(feature = "cli")]
pub use update::{process_updates, update_position_weights};

#[cfg(feature = "cli")]
pub use snapshot::get_weighted_lps;

use std::{process::exit, sync::Arc};

use chrono::{NaiveDateTime, Utc};
use cron::Schedule;
use futures::TryFutureExt;
use metrom_commons::BigUint;
use thiserror::Error;
use tokio::{task::JoinSet, time::sleep};
use tracing::Instrument;

use crate::{
    db::MetromDb,
    s3::S3Client,
    subgraph::{AmmSubgraphOps, BlocksSubgraphOps, MetromSubgraphClient},
    types::MetromContract,
};

use self::{index::IndexError, update::UpdateError};

#[derive(Error, Debug)]
pub enum ChainTaskError {
    #[error("Could not finish the indexing task")]
    Index(#[source] IndexError),
    #[error("Could not finish the update task")]
    Update(#[source] UpdateError),
}

#[tracing::instrument(skip_all, fields(chain_id = %chain_id))]
pub async fn watch<D: MetromDb, A: AmmSubgraphOps, B: BlocksSubgraphOps>(
    db: D,
    s3: Arc<S3Client>,
    updater_contract: Arc<MetromContract>,
    chain_id: BigUint,
    update_schedule: Schedule,
    epoch_schedule: Schedule,
    reorg_offset: BigUint,
    blocks_subgraph_client: Arc<B>,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) {
    let mut next_update_time = match update_schedule.upcoming(Utc).next() {
        Some(res) => res.naive_utc(),
        None => {
            tracing::error!("Could not get upoming update timestamp");
            exit(1);
        }
    };
    tracing::debug!(time = %next_update_time, "Next update time resolved");

    let mut next_epoch_time = match epoch_schedule.upcoming(Utc).next() {
        Some(res) => res.naive_utc(),
        None => {
            tracing::error!("Could not get upoming epoch timestamp");
            exit(1);
        }
    };
    tracing::debug!(time = %next_epoch_time, "Next epoch time resolved");

    let mut join_set = JoinSet::new();
    loop {
        tracing::debug!("Waiting for next update time");
        match should_process_schedule(next_update_time, &update_schedule, true).await {
            Ok(Some(update_time)) => {
                tracing::debug!(
                    old = %next_update_time,
                    new = %update_time,
                    "Updating next update time"
                );
                next_update_time = update_time
            }
            Ok(None) => {
                tracing::warn!(
                    "No next update time was returned while polling schedule with wait until enabled"
                );
                continue;
            }
            Err(err) => {
                tracing::error!(error = ?err, "An error occurred while checking if the next update should be processed");
            }
        }

        tracing::debug!("Processing update");

        tracing::debug!(reorg_offset = %reorg_offset, "Fetching latest valid block");
        let latest_valid_block = match blocks_subgraph_client
            .fetch_latest_block(&reorg_offset)
            .await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "Could not fetch latest block number with reorg offset, skipping update cycle"
                );
                continue;
            }
        };

        let chain_id = chain_id.clone();

        tracing::debug!("Spawning index task");
        join_set.spawn(
            index::index(
                db.clone(),
                chain_id.clone(),
                latest_valid_block.number.clone(),
                metrom_subgraph_client.clone(),
            )
            .in_current_span()
            .map_err(|err| ChainTaskError::Index(err)),
        );

        tracing::debug!("Spawning update task");
        join_set.spawn(
            update::update(
                db.clone(),
                chain_id.clone(),
                latest_valid_block,
                blocks_subgraph_client.clone(),
                amm_subgraph_clients.clone(),
            )
            .in_current_span()
            .map_err(|err| ChainTaskError::Update(err)),
        );

        tracing::debug!("Waiting for index and update tasks to finish");
        while let Some(join_result) = join_set.join_next().await {
            match join_result {
                Err(err) => {
                    tracing::error!(
                        error = ?err,
                        "An error occurred while joining an index/update task"
                    );
                }
                Ok(task_result) => {
                    if let Err(err) = task_result {
                        tracing::error!(error = ?err, "An error occurred in an index/update task");
                    }
                }
            };
        }

        tracing::debug!("Checking if next epoch should be processed");
        match should_process_schedule(next_epoch_time, &epoch_schedule, false).await {
            Ok(Some(epoch_time)) => {
                tracing::debug!(old = %next_epoch_time, new = %epoch_time, "Updating next epoch time");

                if let Err(err) = snapshot::snapshot(
                    db.clone(),
                    s3.clone(),
                    updater_contract.clone(),
                    chain_id,
                    next_epoch_time,
                )
                .await
                {
                    tracing::error!(error = ?err, "Error while processing epoch");
                } else {
                    tracing::debug!("Epoch successfully processed");
                }

                next_epoch_time = epoch_time;
            }
            Ok(None) => {
                tracing::debug!("Not processing epoch: not enough time has elapsed");
            }
            Err(err) => {
                tracing::error!(error = ?err, "An error occurred while checking if the next epoch should be processed");
            }
        }
    }
}

#[derive(Error, Debug)]
pub enum ShouldProcessSchedule {
    #[error("No upcoming time for given schedule")]
    NoUpcoming,
    #[error("Could not convert chrono signed duration to standard library duration")]
    ConvertDuration(#[source] chrono::OutOfRangeError),
}

async fn should_process_schedule(
    next: NaiveDateTime,
    schedule: &Schedule,
    wait_until_next: bool,
) -> Result<Option<NaiveDateTime>, ShouldProcessSchedule> {
    let next_duration = next.signed_duration_since(Utc::now().naive_utc());

    let scheduled_time = schedule
        .after(&next.and_utc())
        .next()
        .ok_or(ShouldProcessSchedule::NoUpcoming)?
        .naive_utc();

    if next_duration.num_seconds() <= 0 {
        Ok(Some(scheduled_time))
    } else if wait_until_next {
        let duration = next_duration
            .to_std()
            .map_err(ShouldProcessSchedule::ConvertDuration)?;
        sleep(duration).await;
        Ok(Some(scheduled_time))
    } else {
        Ok(None)
    }
}
