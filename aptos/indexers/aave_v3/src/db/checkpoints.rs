use alloy::primitives::U64;
use chrono::{NaiveDateTime, Utc};
use metrom_aptos_indexer_sdk::{types::AptosIndexerDb, utils::native_u64_to_wrapped_u64};
use tracing::Instrument;

use super::Db;

#[async_trait::async_trait]
impl AptosIndexerDb for Db {
    async fn get_latest_indexed_version(&self, chain_id: i32) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_opt(
                "SELECT last_success_version FROM checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .in_current_span()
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
        self.pool
            .get()
            .in_current_span()
            .await?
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
            .in_current_span()
            .await?;
        Ok(())
    }
}
