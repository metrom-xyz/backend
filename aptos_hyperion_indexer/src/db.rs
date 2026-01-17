use alloy::primitives::U64;
use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_aptos_indexer_sdk::{
    traits::{AptosIndexerDb, BatchAptosIndexerDb, Checkpoint},
    utils::native_u64_to_wrapped_u64,
};
use metrom_commons::db;

pub mod pools;
pub mod positions;
pub mod ticks;
pub mod tokens;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
}

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            pool: db::connect(connection_string, ca_certificate_path, pool_size)
                .await
                .context("Could not connect to the database")?,
        })
    }
}

#[async_trait::async_trait]
impl AptosIndexerDb for Db {
    type BatchDb = BatchDb;

    async fn get_latest_indexed_version(&self, chain_id: i32) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_version FROM checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;
        if let Some(row) = maybe_row {
            let version: U64 = row.try_get("last_success_version")?;
            let version: u64 = version.try_into().unwrap(); //safe to unwrap
            Ok(Some(version))
        } else {
            Ok(None)
        }
    }

    async fn begin_indexing_batch(&self) -> anyhow::Result<BatchDb> {
        let db_client = self.pool.get().await?;
        db_client.execute("BEGIN", &[]).await?;

        Ok(BatchDb {
            counter: 0,
            client: db_client,
        })
    }
}

pub struct BatchDb {
    counter: usize,
    client: deadpool_postgres::Client,
}

#[async_trait::async_trait]
impl BatchAptosIndexerDb for BatchDb {
    async fn commit_indexing_batch(
        &mut self,
        chain_id: i32,
        checkpoint: Checkpoint,
        stale_data_cutoff: Option<NaiveDateTime>,
    ) -> anyhow::Result<u64> {
        let mut deleted_pool_versions = 0;
        let mut deleted_tick_versions = 0;
        let mut deleted_position_versions = 0;

        // We only delete stale data if a cutoff date is specified and once every 5 checkpointings are done,
        // to avoid running this heavy operation too often
        if let Some(stale_data_cutoff) = stale_data_cutoff
            && self.counter % 5 == 0
        {
            deleted_pool_versions = self
                .client
                .execute(
                    "DELETE FROM pool_versions pv
                    WHERE pv.chain_id = $1
                    AND pv.\"timestamp\" < $2
                    AND EXISTS (
                        SELECT 1
                        FROM pool_versions newer
                        WHERE newer.chain_id = pv.chain_id
                            AND newer.pool_id = pv.pool_id
                            AND newer.\"timestamp\" > pv.\"timestamp\"
                    )",
                    &[&chain_id, &stale_data_cutoff],
                )
                .await?;

            deleted_tick_versions = self
                .client
                .execute(
                    "DELETE FROM tick_versions tv
                    WHERE tv.chain_id = $1
                    AND tv.\"timestamp\" < $2
                    AND EXISTS (
                        SELECT 1
                        FROM tick_versions newer
                        WHERE newer.chain_id = tv.chain_id
                            AND newer.pool_id = tv.pool_id
                            AND newer.tick_id = tv.tick_id
                            AND newer.\"timestamp\" > tv.\"timestamp\"
                    )",
                    &[&chain_id, &stale_data_cutoff],
                )
                .await?;

            deleted_position_versions = self
                .client
                .execute(
                    "DELETE FROM position_versions pv
                    WHERE pv.chain_id = $1
                    AND pv.\"timestamp\" < $2
                    AND EXISTS (
                        SELECT 1
                        FROM position_versions newer
                        WHERE newer.chain_id = pv.chain_id
                            AND newer.pool_id = pv.pool_id
                            AND newer.position_id = pv.position_id
                            AND newer.\"timestamp\" > pv.\"timestamp\"
                    )",
                    &[&chain_id, &stale_data_cutoff],
                )
                .await?;
        }

        self.client
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_version,
                    last_success_timestamp,
                    last_updated
                ) VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_id)
                DO UPDATE
                SET
                    last_success_version = EXCLUDED.last_success_version,
                    last_success_timestamp = EXCLUDED.last_success_timestamp,
                    last_updated = EXCLUDED.last_updated",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(checkpoint.version)?,
                    &checkpoint.timestamp,
                    &Utc::now().naive_utc(),
                ],
            )
            .await?;

        self.client.execute("COMMIT", &[]).await?;

        self.counter += 1;

        Ok(deleted_pool_versions + deleted_tick_versions + deleted_position_versions)
    }
}
