pub mod campaigns;
pub mod claims;
pub mod distribute_rewards;
pub mod metroms;
pub mod tokens;
pub mod transactions;
pub mod whitelisted_tokens;

use alloy::primitives::U64;
use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_commons::db;

use crate::utils::native_u64_to_wrapped_u64;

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

    pub async fn get_latest_indexed_slot(&self, chain_id: i32) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_slot FROM checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;
        if let Some(row) = maybe_row {
            let slot: U64 = row.try_get("last_success_slot")?;
            let slot: u64 = slot.try_into().unwrap(); //safe to unwrap
            Ok(Some(slot))
        } else {
            Ok(None)
        }
    }

    pub async fn update_checkpointing(
        &self,
        chain_id: i32,
        slot: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_slot,
                    last_updated,
                    last_success_timestamp
                ) VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_id)
                DO UPDATE
                SET
                    last_success_slot = GREATEST(checkpoints.last_success_slot, EXCLUDED.last_success_slot),
                    last_updated = EXCLUDED.last_updated,
                    last_success_timestamp = GREATEST(checkpoints.last_success_timestamp, EXCLUDED.last_success_timestamp)",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(slot)?,
                    &Utc::now().naive_utc(),
                    &timestamp,
                ],
            )
            .await?;
        Ok(())
    }

    pub async fn begin_indexing(&self) -> anyhow::Result<BatchDb> {
        let db_client = self.pool.get().await?;
        db_client.execute("BEGIN", &[]).await?;

        Ok(BatchDb(db_client))
    }
}

pub struct BatchDb(deadpool_postgres::Client);

impl BatchDb {
    pub async fn update_checkpointing(
        &self,
        chain_id: i32,
        slot: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_slot,
                    last_updated,
                    last_success_timestamp
                ) VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_id)
                DO UPDATE
                SET
                    last_success_slot = GREATEST(checkpoints.last_success_slot, EXCLUDED.last_success_slot),
                    last_updated = EXCLUDED.last_updated,
                    last_success_timestamp = GREATEST(checkpoints.last_success_timestamp, EXCLUDED.last_success_timestamp)",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(slot)?,
                    &Utc::now().naive_utc(),
                    &timestamp,
                ],
            )
            .await?;
        Ok(())
    }

    pub async fn commit(&mut self) -> anyhow::Result<()> {
        self.0.execute("COMMIT", &[]).await?;
        Ok(())
    }

    pub async fn rollback(&mut self) -> anyhow::Result<()> {
        self.0.execute("ROLLBACK", &[]).await?;
        Ok(())
    }
}
