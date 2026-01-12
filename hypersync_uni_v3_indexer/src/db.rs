mod pools;
mod positions;
mod ticks;
mod tokens;

use std::{sync::Arc, time::Duration};

use alloy::{primitives::U64, rpc::types::Block};
use chrono::{DateTime, Utc};
use metrom_chain_adapter_client::ChainAdapterClient;

use crate::utils::native_u64_to_wrapped_u64;

#[derive(Clone)]
pub struct Db {
    chain_id: i32,
    pool: deadpool_postgres::Pool,
}

impl Db {
    pub fn connect(chain_id: i32, pool: deadpool_postgres::Pool) -> Self {
        Self { chain_id, pool }
    }

    pub async fn get_latest_indexed_block(&self) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_block_number FROM checkpoints WHERE chain_id = $1",
                &[&self.chain_id],
            )
            .await?;
        if let Some(row) = maybe_row {
            let block: U64 = row.try_get("last_success_block_number")?;
            let block: u64 = block.try_into().unwrap(); //safe to unwrap
            Ok(Some(block))
        } else {
            Ok(None)
        }
    }

    pub async fn begin_indexing_batch(
        &self,
        chain_adapter_client: Arc<ChainAdapterClient>,
    ) -> anyhow::Result<AtomicDb> {
        let db_client = self.pool.get().await?;
        db_client.execute("BEGIN", &[]).await?;

        Ok(AtomicDb {
            chain_id: self.chain_id,
            chain_adapter_client,
            db_client,
        })
    }
}

pub struct AtomicDb {
    chain_id: i32,
    chain_adapter_client: Arc<ChainAdapterClient>,
    db_client: deadpool_postgres::Client,
}

impl AtomicDb {
    pub async fn commit_indexing_batch(
        &self,
        last_success_block: Block,
        stale_data_cutoff_seconds: u64,
    ) -> anyhow::Result<()> {
        let last_success_timestamp =
            DateTime::from_timestamp(last_success_block.header.timestamp as i64, 0)
                .unwrap()
                .naive_utc();
        let stale_data_cutoff_date =
            last_success_timestamp - Duration::from_secs(stale_data_cutoff_seconds);

        let deleted_pool_versions = self
            .db_client
            .execute(
                "DELETE FROM pool_versions pv
                USING (
                    SELECT
                        chain_id,
                        pool_id,
                        MAX(timestamp) AS latest_ts
                    FROM pool_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, pool_id
                ) latest
                WHERE pv.chain_id = $1
                    AND pv.pool_id = latest.pool_id
                    AND pv.timestamp < $2
                    AND pv.timestamp < latest.latest_ts",
                &[&self.chain_id, &stale_data_cutoff_date],
            )
            .await?;

        let deleted_tick_versions = self
            .db_client
            .execute(
                "DELETE FROM tick_versions tv
                USING (
                    SELECT
                        chain_id,
                        pool_id,
                        tick_id,
                        MAX(timestamp) AS latest_ts
                    FROM tick_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, pool_id, tick_id
                ) latest
                WHERE tv.chain_id = $1
                    AND tv.pool_id = latest.pool_id
                    AND tv.tick_id = latest.tick_id
                    AND tv.timestamp < $2
                    AND tv.timestamp < latest.latest_ts",
                &[&self.chain_id, &stale_data_cutoff_date],
            )
            .await?;

        let deleted_position_versions = self
            .db_client
            .execute(
                "DELETE FROM position_versions pv
                USING (
                    SELECT
                        chain_id,
                        pool_id,
                        position_id,
                        MAX(timestamp) AS latest_ts
                    FROM position_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, pool_id, position_id
                ) latest
                WHERE pv.chain_id = $1
                    AND pv.pool_id = latest.pool_id
                    AND pv.position_id = latest.position_id
                    AND pv.timestamp < $2
                    AND pv.timestamp < latest.latest_ts",
                &[&self.chain_id, &stale_data_cutoff_date],
            )
            .await?;

        self.db_client
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_block_number,
                    last_success_timestamp,
                    last_updated
                ) VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_id)
                DO UPDATE
                SET
                    last_success_block_number = EXCLUDED.last_success_block_number,
                    last_success_timestamp = EXCLUDED.last_success_timestamp,
                    last_updated = EXCLUDED.last_updated",
                &[
                    &self.chain_id,
                    &native_u64_to_wrapped_u64(last_success_block.header.number)?,
                    &last_success_timestamp,
                    &Utc::now().naive_utc(),
                ],
            )
            .await?;

        self.db_client.execute("COMMIT", &[]).await?;

        tracing::info!(
            "Deleted {} stale rows and persisted checkpoint with block number {} at date {}",
            deleted_pool_versions + deleted_tick_versions + deleted_position_versions,
            last_success_block.header.number,
            last_success_timestamp,
        );

        Ok(())
    }
}
