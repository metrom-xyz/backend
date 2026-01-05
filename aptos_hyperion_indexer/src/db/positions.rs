use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_aptos_indexer_sdk::{
    types::ProcessableTransaction,
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_commons::types::address::Address;

use super::Db;

pub struct Position {
    pub id: Address,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: U256,
    pub deleted: bool,
}

impl Db {
    pub async fn get_or_create_position(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        id: Address,
        lower_tick: i32,
        upper_tick: i32,
    ) -> anyhow::Result<Position> {
        let mut connection = self.pool.get().await?;

        let row = connection
            .query_opt(
                "SELECT liquidity, deleted
                FROM position_versions
                WHERE chain_id = $1
                    AND pool_id = $2
                    AND position_id = $3
                ORDER BY block_number DESC
                LIMIT 1",
                &[&chain_id, &pool_id, &id],
            )
            .await?;

        Ok(if let Some(row) = row {
            Position {
                id,
                lower_tick,
                upper_tick,
                liquidity: row.try_get("liquidity")?,
                deleted: row.try_get("deleted")?,
            }
        } else {
            let db_transaction = connection.transaction().await?;
            db_transaction
                .execute(
                    "INSERT INTO positions(
                        chain_id,
                        id,
                        pool_id,
                        lower_tick,
                        upper_tick
                    ) VALUES ($1, $2, $3, $4, $5)",
                    &[&chain_id, &id, &pool_id, &lower_tick, &upper_tick],
                )
                .await?;
            db_transaction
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
            db_transaction.commit().await?;

            Position {
                id,
                lower_tick,
                upper_tick,
                liquidity: U256::ZERO,
                deleted: false,
            }
        })
    }

    pub async fn get_position_or_throw(
        &self,
        chain_id: i32,
        id: Address,
    ) -> anyhow::Result<Position> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT
                    p.lower_tick,
                    p.upper_tick,
                    pv.owner,
                    pv.liquidity,
                    pv.deleted
                FROM positions p
                    JOIN position_versions pv ON pv.chain_id = p.chain_id
                        AND pv.position_id = p.id
                WHERE p.chain_id = $1 AND p.id = $2
                ORDER BY pv.block_number DESC
                LIMIT 1",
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
            liquidity: row.try_get("liquidity")?,
            deleted: row.try_get("deleted")?,
        })
    }

    pub async fn update_position(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        position: Position,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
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
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                ON CONFLICT (chain_id, pool_id, position_id, block_number)
                DO UPDATE
                SET
                    owner = EXCLUDED.owner,
                    liquidity = EXCLUDED.liquidity,
                    deleted = EXCLUDED.deleted,
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &chain_id,
                    &pool_id,
                    &position.id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &Address::ZERO_B256,
                    &position.liquidity,
                    &position.deleted,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update position with id {} on pool with id {} in chain with id {}",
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

        let mut connection = self.pool.get().await?;

        let object_ids: Vec<Address> = object_id_to_owners.keys().copied().collect();

        let updated_positions = connection
            .query(
                "SELECT DISTINCT ON (chain_id, pool_id, position_id)
                    pool_id,
                    position_id,
                    owner,
                    liquidity,
                    deleted
                FROM position_versions
                WHERE chain_id = $1 AND position_id = ANY($2)
                ORDER BY chain_id, pool_id, position_id, block_number DESC",
                &[&chain_id, &object_ids],
            )
            .await
            .with_context(|| {
                format!("Could not fetch positions by id in chain with id {chain_id}")
            })?;

        #[derive(Default)]
        struct UpdatePositionsParams {
            ids: Vec<Address>,
            pool_ids: Vec<Address>,
            owners: Vec<Address>,
            liquidities: Vec<U256>,
            deleteds: Vec<bool>,
        }

        #[derive(Default)]
        struct InsertLiquidityTransfersParams {
            ids: Vec<Vec<u8>>,
            pool_ids: Vec<Address>,
            position_ids: Vec<Address>,
            timestamps: Vec<NaiveDateTime>,
            froms: Vec<Address>,
            tos: Vec<Address>,
        }

        let mut update_position_params = UpdatePositionsParams::default();
        let mut insert_liquidity_transfer_params = InsertLiquidityTransfersParams::default();
        for position in updated_positions {
            let id: Address = position.try_get("position_id")?;
            let current_owner: Address = position.try_get("owner")?;

            if let Some(new_owner) = object_id_to_owners.remove(&id)
                && new_owner != current_owner
            {
                let pool_id = position.try_get("pool_id")?;

                update_position_params.ids.push(id);
                update_position_params.pool_ids.push(pool_id);
                update_position_params.owners.push(new_owner);
                update_position_params
                    .liquidities
                    .push(position.try_get("liquidity")?);
                update_position_params
                    .deleteds
                    .push(position.try_get("deleted")?);

                if !current_owner.is_zero() {
                    insert_liquidity_transfer_params
                        .ids
                        .push(get_event_id(transaction, 10_000_000_000));
                    insert_liquidity_transfer_params.pool_ids.push(pool_id);
                    insert_liquidity_transfer_params
                        .position_ids
                        .push(position.try_get("position_id")?);
                    insert_liquidity_transfer_params
                        .timestamps
                        .push(transaction.timestamp);
                    insert_liquidity_transfer_params.froms.push(current_owner);
                    insert_liquidity_transfer_params.tos.push(new_owner);
                }
            }
        }

        let db_transaction = connection.transaction().await?;

        db_transaction
            .query(
                "INSERT INTO position_versions(
                    chain_id,
                    block_number,
                    \"timestamp\",
                    pool_id,
                    position_id,
                    owner,
                    liquidity,
                    deleted
                )
                SELECT
                    $1,
                    $2,
                    $3,
                    pool_id,
                    position_id,
                    owner,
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
                    owner,
                    liquidity,
                    deleted
                )
                ON CONFLICT (chain_id, pool_id, position_id, block_number)
                DO UPDATE SET
                    owner = EXCLUDED.owner,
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
            .with_context(|| format!("Could not update positions"))?;

        db_transaction
            .query(
                "INSERT INTO liquidity_transfers(
                    chain_id,
                    id,
                    pool_id,
                    position_id,
                    \"timestamp\",
                    \"from\",
                    \"to\"
                )
                SELECT
                    $1,
                    id,
                    pool_id,
                    position_id,
                    \"timestamp\",
                    \"from\",
                    \"to\"
                FROM UNNEST(
                    $2::BYTEA[],
                    $3::BYTEA[],
                    $4::BYTEA[],
                    $5::TIMESTAMP[],
                    $6::BYTEA[],
                    $7::BYTEA[]
                )
                AS t(
                    id,
                    pool_id,
                    position_id,
                    \"timestamp\",
                    \"from\",
                    \"to\"
                )
                ON CONFLICT (chain_id, position_id, id)
                DO NOTHING",
                &[
                    &chain_id,
                    &insert_liquidity_transfer_params.ids,
                    &insert_liquidity_transfer_params.pool_ids,
                    &insert_liquidity_transfer_params.position_ids,
                    &insert_liquidity_transfer_params.timestamps,
                    &insert_liquidity_transfer_params.froms,
                    &insert_liquidity_transfer_params.tos,
                ],
            )
            .await
            .with_context(|| format!("Could not insert liquidity transfers"))?;

        db_transaction.commit().await?;

        Ok(())
    }
}
