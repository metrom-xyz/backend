use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_commons::types::address::Address;

use super::BatchDb;

pub struct Tick {
    id: i32,
    liquidity_gross: U256,
    liquidity_net: I256,
    updated: bool,
}

impl Tick {
    pub fn increase_liquidity_gross(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_gross = self
                .liquidity_gross
                .checked_add(delta)
                .context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_liquidity_gross(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_gross = self
                .liquidity_gross
                .checked_sub(delta)
                .context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn increase_liquidity_net(&mut self, delta: I256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_net = self.liquidity_net.checked_add(delta).context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_liquidity_net(&mut self, delta: I256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity_net = self.liquidity_net.checked_sub(delta).context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }
}

impl BatchDb {
    pub async fn get_or_create_tick(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        id: i32,
    ) -> anyhow::Result<Tick> {
        let row = self
            .0
            .query_opt(
                "SELECT
                    liquidity_gross,
                    liquidity_net
                FROM tick_versions
                WHERE chain_id = $1
                    AND pool_id = $2
                    AND tick_id = $3
                ORDER BY block_number DESC
                LIMIT 1",
                &[&chain_id, &pool_id, &id],
            )
            .await?;

        Ok(if let Some(row) = row {
            Tick {
                id,
                liquidity_gross: row.try_get("liquidity_gross")?,
                liquidity_net: row.try_get("liquidity_net")?,
                updated: false,
            }
        } else {
            self.0
                .execute(
                    "INSERT INTO ticks(chain_id, pool_id, id) VALUES ($1, $2, $3)",
                    &[&chain_id, &pool_id, &id],
                )
                .await?;
            self.0
                .execute(
                    "INSERT INTO tick_versions(
                        chain_id,
                        pool_id,
                        tick_id,
                        block_number,
                        \"timestamp\",
                        liquidity_gross,
                        liquidity_net
                    ) VALUES ($1, $2, $3, $4, $5, $6, $7)
                    ON CONFLICT (chain_id, pool_id, tick_id, block_number)
                    DO NOTHING",
                    &[
                        &chain_id,
                        &pool_id,
                        &id,
                        &native_u64_to_wrapped_u64(transaction.block_number)?,
                        &transaction.timestamp,
                        &U256::ZERO,
                        &I256::ZERO,
                    ],
                )
                .await?;

            Tick {
                id,
                liquidity_gross: U256::ZERO,
                liquidity_net: I256::ZERO,
                updated: false,
            }
        })
    }

    pub async fn update_tick(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        tick: Tick,
    ) -> anyhow::Result<()> {
        if !tick.updated {
            return Ok(());
        }

        self.0
            .execute(
                "INSERT INTO tick_versions(
                    chain_id,
                    pool_id,
                    tick_id,
                    block_number,
                    \"timestamp\",
                    liquidity_gross,
                    liquidity_net
                ) VALUES ($1, $2, $3, $4, $5, $6, $7)
                ON CONFLICT (chain_id, pool_id, tick_id, block_number)
                DO UPDATE
                SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    liquidity_gross = EXCLUDED.liquidity_gross,
                    liquidity_net = EXCLUDED.liquidity_net",
                &[
                    &chain_id,
                    &pool_id,
                    &tick.id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &tick.liquidity_gross,
                    &tick.liquidity_net,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update tick with id {} on pool with id {} in chain with id {}",
                    tick.id, pool_id, chain_id
                )
            })?;

        Ok(())
    }
}
