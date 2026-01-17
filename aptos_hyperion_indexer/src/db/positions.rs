use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_commons::types::address::Address;

use super::BatchDb;

pub struct Position {
    id: Address,
    lower_tick: i32,
    upper_tick: i32,
    owner: Address,
    liquidity: U256,
    deleted: bool,
    updated: bool,
}

impl Position {
    pub fn id(&self) -> Address {
        self.id
    }

    pub fn lower_tick(&self) -> i32 {
        self.lower_tick
    }

    pub fn upper_tick(&self) -> i32 {
        self.upper_tick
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

    pub fn update_deleted(&mut self, deleted: bool) {
        if self.deleted != deleted {
            self.updated = true;
            self.deleted = deleted;
        }
    }
}

impl BatchDb {
    pub async fn get_or_create_position(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        id: Address,
        lower_tick: i32,
        upper_tick: i32,
    ) -> anyhow::Result<Position> {
        let row = self
            .client
            .query_opt(
                "SELECT \"owner\", liquidity, deleted
                FROM positions
                WHERE chain_id = $1 AND pool_id = $2 AND id = $3",
                &[&chain_id, &pool_id, &id],
            )
            .await?;

        Ok(if let Some(row) = row {
            Position {
                id,
                lower_tick,
                upper_tick,
                owner: row.try_get("owner")?,
                liquidity: row.try_get("liquidity")?,
                deleted: row.try_get("deleted")?,
                updated: false,
            }
        } else {
            self.client
                .execute(
                    "INSERT INTO positions(
                        chain_id,
                        pool_id,
                        id,
                        lower_tick,
                        upper_tick,
                        \"owner\",
                        liquidity,
                        deleted
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4,
                        $5,
                        '\\x0000000000000000000000000000000000000000000000000000000000000000',
                        0,
                        FALSE
                    )",
                    &[&chain_id, &pool_id, &id, &lower_tick, &upper_tick],
                )
                .await?;

            self.client
                .execute(
                    "INSERT INTO position_versions(
                        chain_id,
                        pool_id,
                        position_id,
                        block_number,
                        \"timestamp\",
                        owner,
                        liquidity,
                        deleted
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4,
                        $5,
                        '\\x0000000000000000000000000000000000000000000000000000000000000000',
                        0,
                        FALSE
                    )",
                    &[
                        &chain_id,
                        &pool_id,
                        &id,
                        &native_u64_to_wrapped_u64(transaction.block_number)?,
                        &transaction.timestamp,
                    ],
                )
                .await?;

            Position {
                id,
                lower_tick,
                upper_tick,
                owner: Address::ZERO_B256,
                liquidity: U256::ZERO,
                deleted: false,
                updated: false,
            }
        })
    }

    pub async fn get_position_or_throw(
        &self,
        chain_id: i32,
        id: Address,
    ) -> anyhow::Result<Position> {
        let row = self
            .client
            .query_opt(
                "SELECT \"owner\", lower_tick, upper_tick, liquidity, deleted
                FROM positions
                WHERE chain_id = $1 AND id = $2",
                &[&chain_id, &id],
            )
            .await?;

        let row = match row {
            Some(row) => row,
            None => {
                anyhow::bail!(
                    "Could not find position in chain with id {chain_id} with id {id} in the database"
                );
            }
        };

        Ok(Position {
            id,
            lower_tick: row.try_get("lower_tick")?,
            upper_tick: row.try_get("upper_tick")?,
            owner: row.try_get("owner")?,
            liquidity: row.try_get("liquidity")?,
            deleted: row.try_get("deleted")?,
            updated: false,
        })
    }

    pub async fn update_position(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        position: Position,
    ) -> anyhow::Result<()> {
        if !position.updated {
            return Ok(());
        }

        self.client
            .execute(
                "UPDATE positions
                SET liquidity = $1, deleted = $2, \"owner\" = $3
                WHERE chain_id = $4 AND pool_id = $5 AND id = $6",
                &[
                    &position.liquidity,
                    &position.deleted,
                    &position.owner,
                    &chain_id,
                    &pool_id,
                    &position.id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update position with id {} on pool with id {} in chain with id {}",
                    position.id, pool_id, chain_id
                )
            })?;

        self.client
            .execute(
                "INSERT INTO position_versions(
                    chain_id,
                    pool_id,
                    position_id,
                    block_number,
                    \"timestamp\",
                    \"owner\",
                    liquidity,
                    deleted
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                ON CONFLICT (chain_id, pool_id, position_id, block_number)
                DO UPDATE
                SET
                    \"owner\" = EXCLUDED.\"owner\",
                    liquidity = EXCLUDED.liquidity,
                    deleted = EXCLUDED.deleted,
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &chain_id,
                    &pool_id,
                    &position.id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &position.owner,
                    &position.liquidity,
                    &position.deleted,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not upsert position with id {} on pool with id {} in chain with id {}",
                    position.id, pool_id, chain_id
                )
            })?;

        Ok(())
    }

    pub async fn update_position_owners(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        mut object_id_to_owners: HashMap<Address, Address>,
    ) -> anyhow::Result<()> {
        if object_id_to_owners.is_empty() {
            return Ok(());
        }

        let object_ids: Vec<Address> = object_id_to_owners.keys().copied().collect();

        let updated_positions = self
            .client
            .query(
                "SELECT
                    pool_id,
                    id,
                    lower_tick,
                    upper_tick,
                    \"owner\",
                    liquidity,
                    deleted
                FROM positions
                WHERE chain_id = $1 AND id = ANY($2)",
                &[&chain_id, &object_ids],
            )
            .await
            .with_context(|| {
                format!("Could not fetch positions by id in chain with id {chain_id}")
            })?;

        #[derive(Default)]
        struct UpdatePositionsParams {
            pool_ids: Vec<Address>,
            ids: Vec<Address>,
            lower_ticks: Vec<i32>,
            upper_ticks: Vec<i32>,
            owners: Vec<Address>,
            liquidities: Vec<U256>,
            deleteds: Vec<bool>,
        }

        let mut update_position_params = UpdatePositionsParams::default();
        for position in updated_positions {
            let id: Address = position.try_get("id")?;
            let current_owner: Address = position.try_get("owner")?;

            if let Some(new_owner) = object_id_to_owners.remove(&id)
                && new_owner != current_owner
            {
                let pool_id = position.try_get("pool_id")?;

                update_position_params.pool_ids.push(pool_id);
                update_position_params.ids.push(id);
                update_position_params
                    .lower_ticks
                    .push(position.try_get("lower_tick")?);
                update_position_params
                    .upper_ticks
                    .push(position.try_get("upper_tick")?);
                update_position_params.owners.push(new_owner);
                update_position_params
                    .liquidities
                    .push(position.try_get("liquidity")?);
                update_position_params
                    .deleteds
                    .push(position.try_get("deleted")?);
            }
        }

        self.client
            .query(
                "INSERT INTO positions(
                    chain_id,
                    pool_id,
                    id,
                    lower_tick,
                    upper_tick,
                    \"owner\",
                    liquidity,
                    deleted
                )
                SELECT
                    $1,
                    pool_id,
                    id,
                    lower_tick,
                    upper_tick,
                    \"owner\",
                    liquidity,
                    deleted
                FROM UNNEST(
                    $2::BYTEA[],
                    $3::BYTEA[],
                    $4::INTEGER[],
                    $5::INTEGER[],
                    $6::BYTEA[],
                    $7::NUMERIC[],
                    $8::BOOLEAN[]
                )
                AS t(
                    pool_id,
                    id,
                    lower_tick,
                    upper_tick,
                    \"owner\",
                    liquidity,
                    deleted
                )
                ON CONFLICT (chain_id, pool_id, id)
                DO UPDATE SET \"owner\" = EXCLUDED.\"owner\"",
                &[
                    &chain_id,
                    &update_position_params.pool_ids,
                    &update_position_params.ids,
                    &update_position_params.lower_ticks,
                    &update_position_params.upper_ticks,
                    &update_position_params.owners,
                    &update_position_params.liquidities,
                    &update_position_params.deleteds,
                ],
            )
            .await
            .with_context(|| format!("Could not update positions"))?;

        self.client
            .query(
                "INSERT INTO position_versions(
                    chain_id,
                    block_number,
                    \"timestamp\",
                    pool_id,
                    position_id,
                    \"owner\",
                    liquidity,
                    deleted
                )
                SELECT
                    $1,
                    $2,
                    $3,
                    pool_id,
                    position_id,
                    \"owner\",
                    liquidity,
                    deleted
                FROM UNNEST(
                    $4::BYTEA[],
                    $5::BYTEA[],
                    $6::BYTEA[],
                    $7::NUMERIC[],
                    $8::BOOLEAN[]
                )
                AS t(
                    pool_id,
                    position_id,
                    \"owner\",
                    liquidity,
                    deleted
                )
                ON CONFLICT (chain_id, pool_id, position_id, block_number)
                DO UPDATE SET
                    \"owner\" = EXCLUDED.\"owner\",
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &update_position_params.pool_ids,
                    &update_position_params.ids,
                    &update_position_params.owners,
                    &update_position_params.liquidities,
                    &update_position_params.deleteds,
                ],
            )
            .await
            .with_context(|| format!("Could not update position owners"))?;

        Ok(())
    }
}
