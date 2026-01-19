use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_aptos_indexer_sdk::{
    traits::{BatchAptosIndexerDb, ProcessableTransaction},
    utils::native_u64_to_wrapped_u64,
};

use crate::batch_db::db_cache::DbCache;

pub mod db_cache;
pub mod entities;
pub mod pools;
pub mod positions;
pub mod ticks;
pub mod tokens;

pub struct BatchDb {
    client: deadpool_postgres::Client,
    cache: DbCache,
}

impl BatchDb {
    pub fn new(client: deadpool_postgres::Client) -> Self {
        Self {
            client,
            cache: DbCache::default(),
        }
    }

    pub async fn on_processing_transaction(
        &mut self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        if self.cache.block_number() != transaction.block_number {
            // when a transaction is about to be processed, if the block changed
            // we persist the updated entities at the last block
            self.persist_updated_entities(chain_id, transaction)
                .await
                .context("Could not persist updated entities on transaction processing")?;
            self.cache.on_block_change(transaction.block_number);
        }

        Ok(())
    }

    pub async fn on_non_empty_batch_processed(
        &mut self,
        chain_id: i32,
        last_transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        // when done processing a non-empty txs batch we always persist the state
        // no matter what
        self.persist_updated_entities(chain_id, last_transaction)
            .await
            .context("Could not persist entities on batch processed")?;
        Ok(())
    }

    async fn persist_updated_entities(
        &mut self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        self.persist_updated_pools(chain_id, transaction)
            .await
            .with_context(|| {
                format!(
                    "Could not persist pools at block {}",
                    transaction.block_number
                )
            })?;

        self.persist_updated_positions(chain_id, transaction)
            .await
            .with_context(|| {
                format!(
                    "Could not persist positions at block {}",
                    transaction.block_number
                )
            })?;

        self.persist_updated_ticks(chain_id, transaction)
            .await
            .with_context(|| {
                format!(
                    "Could not persist ticks at block {}",
                    transaction.block_number
                )
            })?;

        self.cache.reset_updated_state();

        Ok(())
    }
}

#[async_trait::async_trait]
impl BatchAptosIndexerDb for BatchDb {
    async fn update_checkpointing(
        &mut self,
        chain_id: i32,
        tx_version: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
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
                    &native_u64_to_wrapped_u64(tx_version)?,
                    &timestamp,
                    &Utc::now().naive_utc(),
                ],
            )
            .await?;

        Ok(())
    }

    async fn delete_stale_data(
        &mut self,
        chain_id: i32,
        cutoff: NaiveDateTime,
    ) -> anyhow::Result<u64> {
        let deleted_pool_versions = self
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
                &[&chain_id, &cutoff],
            )
            .await?;

        let deleted_position_versions = self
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
                &[&chain_id, &cutoff],
            )
            .await?;

        let deleted_tick_versions = self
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
                &[&chain_id, &cutoff],
            )
            .await?;

        Ok(deleted_pool_versions + deleted_tick_versions + deleted_position_versions)
    }

    async fn commit(&mut self) -> anyhow::Result<()> {
        self.client.execute("COMMIT", &[]).await?;
        Ok(())
    }
}
