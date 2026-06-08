pub mod campaigns;
pub mod claims;
pub mod distribute_rewards;
pub mod metroms;
pub mod tokens;
pub mod transactions;
pub mod whitelisted_tokens;

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::db;
use metrom_solana_indexer_sdk::db::{latest_indexed_slot, upsert_checkpoint};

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
        latest_indexed_slot(&self.pool.get().await?, chain_id).await
    }

    pub async fn update_checkpointing(
        &self,
        chain_id: i32,
        slot: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        upsert_checkpoint(&self.pool.get().await?, chain_id, slot, timestamp).await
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
        upsert_checkpoint(&self.0, chain_id, slot, timestamp).await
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
