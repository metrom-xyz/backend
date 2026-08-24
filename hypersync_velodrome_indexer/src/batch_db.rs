mod alm_strategies;
mod pools;
mod positions;
mod ticks;
mod tokens;

use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_hypersync_indexer_sdk::traits::{Checkpoint, HyperSyncIndexerBatchDb, ProcessableEvent};

use crate::{cache::Cache, utils::native_u64_to_wrapped_u64};
pub struct BatchDb {
    chain_id: i32,
    client: deadpool_postgres::Client,
}

impl BatchDb {
    pub async fn new(chain_id: i32, client: deadpool_postgres::Client) -> anyhow::Result<Self> {
        client.execute("BEGIN", &[]).await?;
        Ok(Self { chain_id, client })
    }

    pub async fn on_processing_event(
        &mut self,
        cache: &mut Cache,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        if cache.block_number() != event.block_number {
            // when an event is about to be processed, if the block changed
            // we persist the updated entities at the last block
            self.persist_updated_entities(cache, event)
                .await
                .context("Could not persist updated entities on block change")?;
            cache.on_block_change(event.block_number);
        }

        Ok(())
    }

    pub async fn on_non_empty_batch_processed(
        &mut self,
        cache: &mut Cache,
        last_event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        // when done processing a batch we always persist the state
        // no matter what
        self.persist_updated_entities(cache, last_event)
            .await
            .context("Could not persist entities on batch processed")?;
        Ok(())
    }

    pub async fn set_pool_checkpoint(
        &mut self,
        pool_address: metrom_commons::types::address::Address,
        block_number: i64,
    ) -> anyhow::Result<()> {
        self.client
            .execute(
                "UPDATE indexing_checkpoints
                SET last_indexed_block = $3
                WHERE chain_id = $1 AND pool_address = $2",
                &[&self.chain_id, &pool_address, &block_number],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not advance checkpoint for pool {pool_address} to block {block_number} on chain {}",
                    self.chain_id
                )
            })?;
        Ok(())
    }

    async fn persist_updated_entities(
        &mut self,
        cache: &mut Cache,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        self.persist_updated_pools(cache, event)
            .await
            .with_context(|| format!("Could not persist pools at block {}", event.block_number))?;

        self.persist_updated_positions(cache, event)
            .await
            .with_context(|| {
                format!(
                    "Could not persist positions at block {}",
                    event.block_number
                )
            })?;

        self.persist_updated_ticks(cache, event)
            .await
            .with_context(|| format!("Could not persist ticks at block {}", event.block_number))?;

        self.persist_updated_alm_strategies(cache, event)
            .await
            .with_context(|| {
                format!(
                    "Could not persist ALM strategies at block {}",
                    event.block_number
                )
            })?;

        self.persist_updated_alm_strategy_positions(cache, event)
            .await
            .with_context(|| {
                format!(
                    "Could not persist ALM strategy positions at block {}",
                    event.block_number
                )
            })?;

        cache.reset_updated_state();

        Ok(())
    }
}

#[async_trait::async_trait]
impl HyperSyncIndexerBatchDb for BatchDb {
    async fn update_checkpointing(&mut self, checkpoint: Checkpoint) -> anyhow::Result<()> {
        self.client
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
                    &native_u64_to_wrapped_u64(checkpoint.block_number)?,
                    &checkpoint.timestamp,
                    &Utc::now().naive_utc(),
                ],
            )
            .await?;

        Ok(())
    }

    async fn delete_stale_data(&mut self, cutoff: NaiveDateTime) -> anyhow::Result<u64> {
        let deleted_pool_versions = self
            .client
            .execute(
                "DELETE FROM pool_versions pv
                USING (
                    SELECT
                        chain_id,
                        pool_address,
                        MAX(timestamp) AS latest_ts
                    FROM pool_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, pool_address
                ) latest
                WHERE pv.chain_id = $1
                    AND pv.pool_address = latest.pool_address
                    AND pv.timestamp < $2
                    AND pv.timestamp < latest.latest_ts",
                &[&self.chain_id, &cutoff],
            )
            .await?;

        let deleted_tick_versions = self
            .client
            .execute(
                "DELETE FROM tick_versions tv
                USING (
                    SELECT
                        chain_id,
                        pool_address,
                        tick_id,
                        MAX(timestamp) AS latest_ts
                    FROM tick_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, pool_address, tick_id
                ) latest
                WHERE tv.chain_id = $1
                    AND tv.pool_address = latest.pool_address
                    AND tv.tick_id = latest.tick_id
                    AND tv.timestamp < $2
                    AND tv.timestamp < latest.latest_ts",
                &[&self.chain_id, &cutoff],
            )
            .await?;

        let deleted_position_versions = self
            .client
            .execute(
                "DELETE FROM position_versions pv
                USING (
                    SELECT
                        chain_id,
                        pool_address,
                        position_id,
                        MAX(timestamp) AS latest_ts
                    FROM position_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, pool_address, position_id
                ) latest
                WHERE pv.chain_id = $1
                    AND pv.pool_address = latest.pool_address
                    AND pv.position_id = latest.position_id
                    AND pv.timestamp < $2
                    AND pv.timestamp < latest.latest_ts",
                &[&self.chain_id, &cutoff],
            )
            .await?;

        let deleted_alm_strategy_versions = self
            .client
            .execute(
                "DELETE FROM alm_strategy_versions sv
                USING (
                    SELECT
                        chain_id,
                        wrapper_address,
                        MAX(timestamp) AS latest_ts
                    FROM alm_strategy_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, wrapper_address
                ) latest
                WHERE sv.chain_id = $1
                    AND sv.wrapper_address = latest.wrapper_address
                    AND sv.timestamp < $2
                    AND sv.timestamp < latest.latest_ts",
                &[&self.chain_id, &cutoff],
            )
            .await?;

        let deleted_alm_strategy_position_versions = self
            .client
            .execute(
                "DELETE FROM alm_strategy_position_versions pv
                USING (
                    SELECT
                        chain_id,
                        wrapper_address,
                        \"owner\",
                        MAX(timestamp) AS latest_ts
                    FROM alm_strategy_position_versions
                    WHERE chain_id = $1
                    GROUP BY chain_id, wrapper_address, \"owner\"
                ) latest
                WHERE pv.chain_id = $1
                    AND pv.wrapper_address = latest.wrapper_address
                    AND pv.\"owner\" = latest.\"owner\"
                    AND pv.timestamp < $2
                    AND pv.timestamp < latest.latest_ts",
                &[&self.chain_id, &cutoff],
            )
            .await?;

        Ok(deleted_pool_versions
            + deleted_position_versions
            + deleted_tick_versions
            + deleted_alm_strategy_versions
            + deleted_alm_strategy_position_versions)
    }

    async fn commit(&mut self) -> anyhow::Result<()> {
        self.client.execute("COMMIT", &[]).await?;
        Ok(())
    }
}
