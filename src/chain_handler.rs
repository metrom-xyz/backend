mod indexer;
// mod updater;

use std::{sync::Arc, time::Duration};

use anyhow::Context;
use diesel_async::{pg::AsyncPgConnection, pooled_connection::deadpool::Pool};
use tokio::{task::JoinSet, time::interval};
use tracing::info_span;
use tracing_futures::Instrument;

use crate::subgraph::{blocks_client::BlocksSubgraphClient, metrom_client::MetromSubgraphClient};

pub async fn handle_chain(
    db_connection_pool: Pool<AsyncPgConnection>,
    chain_id: u32,
    update_interval_seconds: u32,
    reorg_offset: u8,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> anyhow::Result<()> {
    let update_interval_duration = Duration::from_secs(update_interval_seconds as u64);
    let mut update_interval = interval(update_interval_duration);

    tracing::info!(
        "Running indexer and updater every {}s",
        update_interval_duration.as_secs()
    );

    let mut join_set = JoinSet::new();
    loop {
        update_interval.tick().await;

        let db_connection = db_connection_pool
            .get()
            .await
            .context("Could not get new database connection from pool")?;

        join_set.spawn(
            indexer::index(
                db_connection,
                chain_id,
                reorg_offset,
                blocks_subgraph_client.clone(),
                metrom_subgraph_client.clone(),
            )
            .instrument(info_span!("past-indexer", chain_id)),
        );

        while let Some(join_result) = join_set.join_next().await {
            if let Err(err) = join_result {
                tracing::error!("An error happened in a chain handler task: {:?}", err);
            }
        }
    }
}
