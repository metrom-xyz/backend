use tokio::time::interval;

use crate::{commons::ChainExecutionContext, db::models::Campaign};

pub async fn handle_chain(context: ChainExecutionContext) -> anyhow::Result<()> {
    let mut update_interval = interval(context.update_interval);

    tracing::info!(
        "updating active campaigns state every {}s",
        context.update_interval.as_secs()
    );

    loop {
        update_interval.tick().await;

        let block = match context
            .blocks_subgraph_client
            .fetch_latest_block_number_with_timestamp(context.reorg_offset)
            .await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    "Could not fetch current block number from blocks subgraph: {err:?}"
                );
                continue;
            }
        };

        let mut db_connection = match context.db_connection_pool.get() {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    "Could not get new database connection from pool, skipping update cycle: {err:?}"
                );
                continue;
            }
        };

        let campaigns = match Campaign::get_all_updatable_for_chain_id(
            &mut db_connection,
            context.chain_id,
            block,
        ) {
            Ok(res) => res,
            Err(err) => {
                tracing::error!("Could not fetch active campaigns, skipping update cycle: {err:?}");
                continue;
            }
        };

        tracing::info!("active campaigns: {}", campaigns.len());
    }
}
