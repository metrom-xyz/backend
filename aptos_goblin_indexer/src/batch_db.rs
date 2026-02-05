use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_aptos_indexer_sdk::{
    traits::{BatchAptosIndexerDb, ProcessableTransaction},
    utils::native_u64_to_wrapped_u64,
};

use crate::cache::Cache;

pub mod positions;
pub mod vaults;

pub struct BatchDb {
    client: deadpool_postgres::Client,
}

impl BatchDb {
    pub fn new(client: deadpool_postgres::Client) -> Self {
        Self { client }
    }

    pub async fn on_processing_transaction(
        &mut self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        if cache.block_number() != transaction.block_number {
            // when a transaction is about to be processed, if the block changed
            // we persist the updated entities at the last block
            self.persist_updated_entities(cache, chain_id, transaction)
                .await
                .context("Could not persist updated entities on transaction processing")?;
            cache.on_block_change(transaction.block_number);
        }

        Ok(())
    }

    pub async fn on_non_empty_batch_processed(
        &mut self,
        cache: &mut Cache,
        chain_id: i32,
        last_transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        // when done processing a non-empty txs batch we always persist the state
        // no matter what
        self.persist_updated_entities(cache, chain_id, last_transaction)
            .await
            .context("Could not persist entities on batch processed")?;
        Ok(())
    }

    async fn persist_updated_entities(
        &mut self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        self.persist_updated_positions(cache, chain_id, transaction)
            .await
            .with_context(|| {
                format!(
                    "Could not persist positions at block {}",
                    transaction.block_number
                )
            })?;

        self.persist_updated_vaults(cache, chain_id, transaction)
            .await
            .with_context(|| {
                format!(
                    "Could not persist vaults at block {}",
                    transaction.block_number
                )
            })?;

        cache.reset_updated_state();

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
        let deleted_vault_versions = self
            .client
            .execute(
                "DELETE FROM vault_versions vv
                    WHERE vv.chain_id = $1
                    AND vv.\"timestamp\" < $2
                    AND EXISTS (
                        SELECT 1
                        FROM vault_versions newer
                        WHERE newer.chain_id = vv.chain_id
                            AND newer.vault_id = vv.vault_id
                            AND newer.pool_id = vv.pool_id
                            AND newer.\"timestamp\" > vv.\"timestamp\"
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
                            AND newer.vault_id = pv.vault_id
                            AND newer.pool_id = pv.pool_id
                            AND newer.\"owner\" = pv.\"owner\"
                            AND newer.\"timestamp\" > pv.\"timestamp\"
                    )",
                &[&chain_id, &cutoff],
            )
            .await?;

        Ok(deleted_vault_versions + deleted_position_versions)
    }

    async fn commit(&mut self) -> anyhow::Result<()> {
        self.client.execute("COMMIT", &[]).await?;
        Ok(())
    }
}
