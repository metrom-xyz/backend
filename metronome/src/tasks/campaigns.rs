mod index;
mod snapshot;
mod update;

#[cfg(feature = "cli")]
pub use update::{process_updates, update_position_weights};

#[cfg(feature = "cli")]
pub use snapshot::get_weighted_lps;

use std::{process::exit, sync::Arc};

use chrono::Utc;
use cron::Schedule;
use futures::TryFutureExt;
use metrom_commons::types::BigUint;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    data_manager::DataManager,
    db::MetromDb,
    s3::S3,
    subgraph::{AmmSubgraphOps, BlocksSubgraphOps, MetromSubgraph},
    types::MetromContract,
    utils::should_process_schedule,
};

use self::{index::IndexError, update::UpdateError};

#[derive(Error, Debug)]
pub enum InnerTaskError {
    #[error("Could not finish the indexing task")]
    Index(#[source] IndexError),
    #[error("Could not finish the update task")]
    Update(#[source] UpdateError),
}

#[tracing::instrument(skip_all, fields(chain_id = %chain_id))]
pub async fn update_campaigns<
    D: MetromDb,
    S: S3,
    DM: DataManager,
    A: AmmSubgraphOps,
    B: BlocksSubgraphOps,
    M: MetromSubgraph,
>(
    db: D,
    s3: Arc<S>,
    data_manager_client: Arc<DM>,
    metrom_contract: Arc<MetromContract>,
    chain_id: BigUint,
    update_schedule: Schedule,
    snapshot_schedule: Schedule,
    reorg_offset: BigUint,
    blocks_subgraph_client: Arc<B>,
    metrom_subgraph_client: Arc<M>,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) {
    let mut next_update_time = match update_schedule.upcoming(Utc).next() {
        Some(res) => res.naive_utc(),
        None => {
            tracing::error!("Could not get upcoming update timestamp");
            exit(1);
        }
    };
    tracing::debug!(time = %next_update_time, "Next update time resolved");

    let mut next_snapshot_time = match snapshot_schedule.upcoming(Utc).next() {
        Some(res) => res.naive_utc(),
        None => {
            tracing::error!("Could not get upoming snapshot timestamp");
            exit(1);
        }
    };
    tracing::debug!(time = %next_snapshot_time, "Next snapshot time resolved");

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
        tracing::debug!(reorg_offset = %reorg_offset, "Fetched latest valid block");

        let chain_id = chain_id.clone();

        join_set.spawn(
            index::index(
                db.clone(),
                s3.clone(),
                data_manager_client.clone(),
                amm_subgraph_clients.clone(),
                chain_id.clone(),
                latest_valid_block.number.clone(),
                metrom_subgraph_client.clone(),
            )
            .in_current_span()
            .map_err(|err| InnerTaskError::Index(err)),
        );

        join_set.spawn(
            update::update(
                db.clone(),
                chain_id.clone(),
                latest_valid_block.timestamp,
                blocks_subgraph_client.clone(),
                amm_subgraph_clients.clone(),
            )
            .in_current_span()
            .map_err(|err| InnerTaskError::Update(err)),
        );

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

        tracing::debug!("Checking if next snapshot should be processed");
        match should_process_schedule(next_snapshot_time, &snapshot_schedule, false).await {
            Ok(Some(snapshot_time)) => {
                tracing::debug!(old = %next_snapshot_time, new = %snapshot_time, "Updating next snapshot time");

                if let Err(err) = snapshot::snapshot(
                    next_snapshot_time,
                    db.clone(),
                    data_manager_client.clone(),
                    metrom_contract.clone(),
                    chain_id,
                )
                .await
                {
                    tracing::error!(error = ?err, "Error while processing snapshot");
                }

                next_snapshot_time = snapshot_time;
            }
            Err(err) => {
                tracing::error!(error = ?err, "An error occurred while checking if the next snapshot should be processed");
            }
            _ => {}
        }
    }
}
