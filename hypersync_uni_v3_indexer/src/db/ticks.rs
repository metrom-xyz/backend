use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::types::address::Address;

use crate::utils::{EventData, native_u64_to_wrapped_u64};

use super::AtomicDb;

pub struct Tick {
    id: i32,
    liquidity_gross: U256,
    liquidity_net: I256,
    updated: bool,
}

impl Tick {
    pub fn liquidity_gross(&self) -> U256 {
        self.liquidity_gross
    }

    pub fn liquidity_net(&self) -> I256 {
        self.liquidity_net
    }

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

impl AtomicDb {
    pub async fn get_or_create_tick(
        &self,
        event_data: &EventData,
        pool: Address,
        id: i32,
    ) -> anyhow::Result<Tick> {
        let row = self
            .db_client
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
                &[&self.chain_id, &pool, &id],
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
            self.db_client
                .execute(
                    "INSERT INTO ticks(chain_id, pool_id, id) VALUES ($1, $2, $3)",
                    &[&self.chain_id, &pool, &id],
                )
                .await?;
            self.db_client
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
                        &self.chain_id,
                        &pool,
                        &id,
                        &native_u64_to_wrapped_u64(event_data.block_number)?,
                        &event_data.timestamp,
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
        event_data: &EventData,
        pool: Address,
        tick: Tick,
    ) -> anyhow::Result<()> {
        if !tick.updated {
            return Ok(());
        }

        self.db_client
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
                    &self.chain_id,
                    &pool,
                    &tick.id,
                    &native_u64_to_wrapped_u64(event_data.block_number)?,
                    &event_data.timestamp,
                    &tick.liquidity_gross,
                    &tick.liquidity_net,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update tick with id {} on pool with id {} in chain with id {}",
                    tick.id, pool, self.chain_id
                )
            })?;

        Ok(())
    }
}
