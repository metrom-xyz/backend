use std::time::Duration;

use alloy::primitives::U64;
use chrono::{NaiveDateTime, Utc};
use metrom_aptos_indexer_sdk::{types::AptosIndexerDb, utils::native_u64_to_wrapped_u64};

use super::Db;

#[async_trait::async_trait]
impl AptosIndexerDb for Db {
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

    async fn update_checkpoint(
        &self,
        chain_id: i32,
        last_success_version: u64,
        last_success_timestamp: Option<NaiveDateTime>,
    ) -> anyhow::Result<()> {
        self.pool.get().await?
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_version,
                    last_updated,
                    last_success_timestamp
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4
                )
                ON CONFLICT (chain_id)
                DO UPDATE
                SET
                    last_success_version = EXCLUDED.last_success_version,
                    last_updated = EXCLUDED.last_updated,
                    last_success_timestamp = COALESCE(EXCLUDED.last_success_timestamp, checkpoints.last_success_timestamp)",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(last_success_version)?,
                    &Utc::now().naive_utc(),
                    &last_success_timestamp,
                ],
            )
            .await?;
        Ok(())
    }
}

impl Db {
    pub async fn delete_stale_data(
        &self,
        chain_ids: &[i32],
        cutoff_seconds: u64,
    ) -> anyhow::Result<()> {
        let mut db_connection = self.pool.get().await?;

        for chain_id in chain_ids {
            let row = self
                .pool
                .get()
                .await?
                .query_one(
                    "SELECT last_success_timestamp FROM checkpoints WHERE chain_id = $1",
                    &[&chain_id],
                )
                .await?;
            let last_success_timestamp: NaiveDateTime = row.try_get("last_success_timestamp")?;

            let cutoff_date = last_success_timestamp - Duration::from_secs(cutoff_seconds);

            let db_transaction = db_connection.transaction().await?;

            let deleted_pool_versions = db_transaction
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
                    &[&chain_id, &cutoff_date],
                )
                .await?;

            let deleted_tick_versions = db_transaction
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
                    &[&chain_id, &cutoff_date],
                )
                .await?;

            let deleted_position_versions = db_transaction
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
                    &[&chain_id, &cutoff_date],
                )
                .await?;

            db_transaction.commit().await?;

            tracing::info!(
                "Deleted {} stale rows",
                deleted_pool_versions + deleted_tick_versions + deleted_position_versions
            );
        }

        Ok(())
    }
}
