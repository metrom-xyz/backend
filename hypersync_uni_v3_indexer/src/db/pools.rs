use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::types::address::Address;

use crate::utils::{EventData, native_u64_to_wrapped_u64};

use super::AtomicDb;

pub struct Pool {
    id: Address,
    fee: i32,
    token_0_tvl: U256,
    token_1_tvl: U256,
    tick: i32,
    sqrt_price_x96: U256,
    liquidity: U256,
    updated: bool,
}

impl Pool {
    pub fn id(&self) -> Address {
        self.id
    }

    pub fn fee(&self) -> i32 {
        self.fee
    }

    pub fn token_0_tvl(&self) -> U256 {
        self.token_0_tvl
    }

    pub fn token_1_tvl(&self) -> U256 {
        self.token_1_tvl
    }

    pub fn tick(&self) -> i32 {
        self.tick
    }

    pub fn liquidity(&self) -> U256 {
        self.liquidity
    }

    pub fn update_token_0_tvl(&mut self, token_0_tvl: U256) {
        if self.token_0_tvl != token_0_tvl {
            self.updated = true;
            self.token_0_tvl = token_0_tvl;
        }
    }

    pub fn update_token_1_tvl(&mut self, token_1_tvl: U256) {
        if self.token_1_tvl != token_1_tvl {
            self.updated = true;
            self.token_1_tvl = token_1_tvl;
        }
    }

    pub fn increase_token_0_tvl(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.token_0_tvl = self.token_0_tvl.checked_add(delta).context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn increase_token_1_tvl(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.token_1_tvl = self.token_1_tvl.checked_add(delta).context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_token_0_tvl(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.token_0_tvl = self.token_0_tvl.checked_sub(delta).context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_token_1_tvl(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.token_1_tvl = self.token_1_tvl.checked_sub(delta).context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn update_tick(&mut self, tick: i32) {
        if self.tick != tick {
            self.updated = true;
            self.tick = tick;
        }
    }

    pub fn update_sqrt_price_x96(&mut self, sqrt_price_x96: U256) {
        if self.sqrt_price_x96 != sqrt_price_x96 {
            self.updated = true;
            self.sqrt_price_x96 = sqrt_price_x96;
        }
    }

    pub fn update_liquidity(&mut self, liquidity: U256) {
        if self.liquidity != liquidity {
            self.updated = true;
            self.liquidity = liquidity;
        }
    }

    pub fn increase_liquidity(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity = self.liquidity.checked_add(delta).context("Overflow")?;
            self.updated = true;
        }
        Ok(())
    }

    pub fn decrease_liquidity(&mut self, delta: U256) -> anyhow::Result<()> {
        if !delta.is_zero() {
            self.liquidity = self.liquidity.checked_sub(delta).context("Underflow")?;
            self.updated = true;
        }
        Ok(())
    }
}

impl AtomicDb {
    pub async fn get_all_pool_addresses(&self) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .db_client
            .query(
                "SELECT DISTINCT(id) AS id FROM pools WHERE chain_id = $1",
                &[&self.chain_id],
            )
            .await?;

        let mut addresses = vec![];
        for row in rows {
            addresses.push(row.try_get("id")?);
        }

        Ok(addresses)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pool(
        &self,
        event_data: &EventData,
        address: Address,
        token_0: Address,
        token_1: Address,
        fee: i32,
        tick: i32,
        sqrt_price_x96: U256,
    ) -> anyhow::Result<()> {
        if !self
            .ensure_tokens_exist(vec![token_0, token_1])
            .await
            .context("Could not ensure token 0 and 1 exist in the database")?
        {
            tracing::warn!(
                "Could not ensure tokens {token_0} and/or {token_1} exist for pool {address}"
            );
            return Ok(());
        }

        self.db_client
            .execute(
                "INSERT INTO pools(chain_id, id, token_0, token_1, fee)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT DO NOTHING",
                &[&self.chain_id, &address, &token_0, &token_1, &fee],
            )
            .await?;

        self.db_client
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_id,
                    block_number,
                    \"timestamp\",
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                ON CONFLICT DO NOTHING",
                &[
                    &self.chain_id,
                    &address,
                    &native_u64_to_wrapped_u64(event_data.block_number)?,
                    &event_data.timestamp,
                    &U256::ZERO,
                    &U256::ZERO,
                    &tick,
                    &sqrt_price_x96,
                    &U256::ZERO,
                ],
            )
            .await?;

        Ok(())
    }

    pub async fn get_pool_or_throw(&self, id: Address) -> anyhow::Result<Pool> {
        let row = self
            .db_client
            .query_opt(
                "SELECT
                    p.fee,
                    pv.token_0_tvl,
                    pv.token_1_tvl,
                    pv.tick,
                    pv.sqrt_price_x96,
                    pv.liquidity
                FROM pools p
                    JOIN pool_versions pv ON p.chain_id = pv.chain_id
                        AND p.id = pv.pool_id
                WHERE pv.chain_id = $1 AND pv.pool_id = $2
                ORDER BY pv.block_number DESC
                LIMIT 1",
                &[&self.chain_id, &id],
            )
            .await?;

        let row = match row {
            Some(row) => row,
            None => {
                anyhow::bail!(
                    "Could not find pool in chain with id {} with id {} in the database",
                    self.chain_id,
                    id
                );
            }
        };

        Ok(Pool {
            id,
            token_0_tvl: row.try_get("token_0_tvl")?,
            token_1_tvl: row.try_get("token_1_tvl")?,
            fee: row.try_get("fee")?,
            tick: row.try_get("tick")?,
            sqrt_price_x96: row.try_get("sqrt_price_x96")?,
            liquidity: row.try_get("liquidity")?,
            updated: false,
        })
    }

    pub async fn update_pool(&self, event_data: &EventData, pool: Pool) -> anyhow::Result<()> {
        if !pool.updated {
            return Ok(());
        }

        self.db_client
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_id,
                    block_number,
                    \"timestamp\",
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                ON CONFLICT (chain_id, pool_id, block_number)
                DO UPDATE
                SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    token_0_tvl = EXCLUDED.token_0_tvl,
                    token_1_tvl = EXCLUDED.token_1_tvl,
                    tick = EXCLUDED.tick,
                    sqrt_price_x96 = EXCLUDED.sqrt_price_x96,
                    liquidity = EXCLUDED.liquidity",
                &[
                    &self.chain_id,
                    &pool.id,
                    &native_u64_to_wrapped_u64(event_data.block_number)?,
                    &event_data.timestamp,
                    &pool.token_0_tvl,
                    &pool.token_1_tvl,
                    &pool.tick,
                    &pool.sqrt_price_x96,
                    &pool.liquidity,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update pool with id {} in chain with id {}",
                    pool.id, self.chain_id
                )
            })?;

        Ok(())
    }
}
