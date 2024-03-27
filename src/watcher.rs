mod indexer;
mod updater;

use std::{sync::Arc, time::Duration};

use diesel_async::{pg::AsyncPgConnection, pooled_connection::deadpool::Pool};
use futures::TryFutureExt;
use thiserror::Error;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    db::BigUint,
    subgraph::{
        amm_client::AmmSubgraphClient, blocks_client::BlocksSubgraphClient,
        metrom_client::MetromSubgraphClient,
    },
};

use self::{indexer::IndexError, updater::UpdateError};

#[derive(Error, Debug)]
pub enum ChainTaskError {
    #[error("Could not finish the indexing task")]
    Index(#[from] IndexError),
    #[error("Could not finish the update task")]
    Update(#[from] UpdateError),
}

#[tracing::instrument(skip_all, fields(chain_id = %chain_id))]
pub async fn watch(
    db_connection_pool: Pool<AsyncPgConnection>,
    chain_id: BigUint,
    update_interval_duration: Duration,
    reorg_offset: BigUint,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
    amm_subgraph_clients: Arc<Vec<Arc<AmmSubgraphClient>>>,
) {
    let mut update_interval = tokio::time::interval(update_interval_duration);

    tracing::info!(
        seconds_interval = update_interval_duration.as_secs(),
        "Running indexer and updater",
    );

    let mut join_set = JoinSet::new();
    loop {
        update_interval.tick().await;

        let latest_valid_block = match blocks_subgraph_client
            .fetch_latest_block(&reorg_offset)
            .await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "Could not fetch latest block number with reorg offset, skipping chain update cycle"
                );
                continue;
            }
        };

        let chain_id = chain_id.clone();

        join_set.spawn(
            indexer::index(
                db_connection_pool.clone(),
                chain_id.clone(),
                latest_valid_block.number.clone(),
                metrom_subgraph_client.clone(),
            )
            .in_current_span()
            .map_err(|err| ChainTaskError::Index(err)),
        );
        join_set.spawn(
            updater::update(
                db_connection_pool.clone(),
                chain_id,
                latest_valid_block,
                blocks_subgraph_client.clone(),
                amm_subgraph_clients.clone(),
            )
            .in_current_span()
            .map_err(|err| ChainTaskError::Update(err)),
        );

        while let Some(join_result) = join_set.join_next().await {
            match join_result {
                Err(err) => {
                    tracing::error!(
                        error = ?err,
                        "An error happened while joining an index/update task"
                    );
                }
                Ok(task_result) => {
                    if let Err(err) = task_result {
                        tracing::error!(error = ?err, "An error happened in an index/update task");
                    }
                }
            };
        }
    }
}
