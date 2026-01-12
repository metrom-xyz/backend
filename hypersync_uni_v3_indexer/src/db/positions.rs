use alloy::primitives::{B256, U256};
use anyhow::Context;
use metrom_commons::types::address::Address;

use crate::utils::{EventData, native_u64_to_wrapped_u64};

use super::AtomicDb;

pub struct Position {
    id: B256,
    pool: Address,
    owner: Address,
    liquidity: U256,
    updated: bool,
}

impl Position {
    pub fn liquidity(&self) -> U256 {
        self.liquidity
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

    pub fn update_owner(&mut self, owner: Address) {
        if self.owner != owner {
            self.updated = true;
            self.owner = owner;
        }
    }
}

impl AtomicDb {
    pub async fn get_or_create_position(
        &self,
        event_data: &EventData,
        pool: Address,
        id: B256,
        lower_tick: i32,
        upper_tick: i32,
        direct: bool,
    ) -> anyhow::Result<Position> {
        let row = self
            .db_client
            .query_opt(
                "SELECT owner, liquidity
                FROM position_versions
                WHERE chain_id = $1
                    AND pool_id = $2
                    AND position_id = $3
                ORDER BY block_number DESC
                LIMIT 1",
                &[&self.chain_id, &pool, &id],
            )
            .await?;

        Ok(if let Some(row) = row {
            Position {
                id,
                pool,
                owner: row.try_get("owner")?,
                liquidity: row.try_get("liquidity")?,
                updated: false,
            }
        } else {
            self.db_client
                .execute(
                    "INSERT INTO positions(chain_id, id, pool_id, lower_tick, upper_tick, direct)
                    VALUES ($1, $2, $3, $4, $5, $6)",
                    &[
                        &self.chain_id,
                        &id,
                        &pool,
                        &lower_tick,
                        &upper_tick,
                        &direct,
                    ],
                )
                .await?;
            self.db_client
                .execute(
                    "INSERT INTO position_versions(
                        chain_id,
                        pool_id,
                        position_id,
                        block_number,
                        \"timestamp\",
                        owner,
                        liquidity
                    ) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                    &[
                        &self.chain_id,
                        &pool,
                        &id,
                        &native_u64_to_wrapped_u64(event_data.block_number)?,
                        &event_data.timestamp,
                        &Address::ZERO_B160,
                        &U256::ZERO,
                    ],
                )
                .await?;

            Position {
                id,
                pool,
                owner: Address::ZERO_B160,
                liquidity: U256::ZERO,
                updated: false,
            }
        })
    }

    pub async fn get_nft_position_or_throw(&self, token_id: B256) -> anyhow::Result<Position> {
        let row = self
            .db_client
            .query_opt(
                "SELECT
                    p.pool_id,
                    p.lower_tick,
                    p.upper_tick,
                    pv.owner,
                    pv.liquidity
                FROM positions p
                    JOIN position_versions pv ON pv.chain_id = p.chain_id
                        AND pv.position_id = p.id
                WHERE p.chain_id = $1
                    AND p.id = $2
                ORDER BY pv.block_number DESC
                LIMIT 1",
                &[&self.chain_id, &token_id],
            )
            .await?;

        let row = match row {
            Some(row) => row,
            None => {
                anyhow::bail!(
                    "Could not find position in chain with id {} with id {} in the database",
                    self.chain_id,
                    token_id
                );
            }
        };

        Ok(Position {
            id: token_id,
            pool: row.try_get("pool_id")?,
            owner: row.try_get("owner")?,
            liquidity: row.try_get("liquidity")?,
            updated: false,
        })
    }

    pub async fn get_direct_position_or_throw(
        &self,
        pool: Address,
        id: B256,
    ) -> anyhow::Result<Position> {
        let row = self
            .db_client
            .query_opt(
                "SELECT p.pool_id, pv.owner, pv.liquidity
                FROM positions p
                    JOIN position_versions pv ON pv.chain_id = p.chain_id
                        AND pv.position_id = p.id
                WHERE p.chain_id = $1
                    AND p.pool_id = $2
                    AND p.id = $3
                ORDER BY pv.block_number DESC
                LIMIT 1",
                &[&self.chain_id, &pool, &id],
            )
            .await?;

        let row = match row {
            Some(row) => row,
            None => {
                anyhow::bail!(
                    "Could not find position in chain with id {} with id {} in the database",
                    self.chain_id,
                    id
                );
            }
        };

        Ok(Position {
            id,
            pool: row.try_get("pool_id")?,
            owner: row.try_get("owner")?,
            liquidity: row.try_get("liquidity")?,
            updated: false,
        })
    }

    pub async fn update_position(
        &self,
        event_data: &EventData,
        position: Position,
    ) -> anyhow::Result<()> {
        if !position.updated {
            return Ok(());
        }

        self.db_client
            .execute(
                "INSERT INTO position_versions(
                    chain_id,
                    pool_id,
                    position_id,
                    block_number,
                    \"timestamp\",
                    owner,
                    liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7)
                ON CONFLICT (chain_id, pool_id, position_id, block_number)
                DO UPDATE
                SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    owner = EXCLUDED.owner,
                    liquidity = EXCLUDED.liquidity",
                &[
                    &self.chain_id,
                    &position.pool,
                    &position.id,
                    &native_u64_to_wrapped_u64(event_data.block_number)?,
                    &event_data.timestamp,
                    &position.owner,
                    &position.liquidity,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update position with id {} on pool with id {} in chain with id {}",
                    position.id, position.pool, self.chain_id
                )
            })?;

        Ok(())
    }
}
