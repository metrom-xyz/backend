use alloy::primitives::{B256, I256, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::{types::ProcessableTransaction, utils::get_event_id};

use super::Db;

impl Db {
    pub async fn create_liquidity_change_event(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        event_index: usize,
        pool_id: B256,
        position_id: B256,
        delta: I256,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO liquidity_changes(
                    chain_id,
                    id,
                    pool_id,
                    position_id,
                    \"timestamp\",
                    delta
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &get_event_id(transaction, event_index),
                    &pool_id,
                    &position_id,
                    &transaction.timestamp,
                    &delta,
                ],
            )
            .await
            .context("Could not insert liquidity change event")?;

        Ok(())
    }

    pub async fn create_swap_change_event(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        event_index: usize,
        pool_id: B256,
        tick: i32,
        sqrt_price_x96: U256,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO swap_changes(
                    chain_id,
                    id,
                    pool_id,
                    \"timestamp\",
                    tick,
                    sqrt_price_x96
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &get_event_id(transaction, event_index),
                    &pool_id,
                    &transaction.timestamp,
                    &tick,
                    &sqrt_price_x96,
                ],
            )
            .await
            .context("Could not insert swap change event")?;

        Ok(())
    }
}
