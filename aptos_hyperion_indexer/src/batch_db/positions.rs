use alloy::primitives::U256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_commons::types::address::Address;

use crate::{cache::Cache, entities::position::Position};

use super::BatchDb;

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn create_position(
        &mut self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        id: Address,
        lower_tick: i32,
        upper_tick: i32,
    ) -> anyhow::Result<()> {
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
                )
                VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    '\\x0000000000000000000000000000000000000000000000000000000000000000',
                    0,
                    FALSE
                )
                ON CONFLICT DO NOTHING",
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
                )
                VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    '\\x0000000000000000000000000000000000000000000000000000000000000000',
                    0,
                    FALSE
                )
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &pool_id,
                    &id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                ],
            )
            .await?;

        cache.insert_position(Position::new(
            id,
            pool_id,
            lower_tick,
            upper_tick,
            Address::ZERO_B256,
            U256::ZERO,
            false,
            true,
        ));

        Ok(())
    }

    pub async fn get_position<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        id: Address,
    ) -> anyhow::Result<Option<&'a mut Position>> {
        if !cache.contains_position(id)
            && let Some(row) = self
                .client
                .query_opt(
                    "SELECT
                        \"owner\",
                        pool_id,
                        lower_tick,
                        upper_tick,
                        liquidity,
                        deleted
                    FROM positions
                    WHERE chain_id = $1 AND id = $2",
                    &[&chain_id, &id],
                )
                .await?
        {
            {
                cache.insert_position(Position::new(
                    id,
                    row.try_get("pool_id")?,
                    row.try_get("lower_tick")?,
                    row.try_get("upper_tick")?,
                    row.try_get("owner")?,
                    row.try_get("liquidity")?,
                    row.try_get("deleted")?,
                    false,
                ));
                assert!(
                    cache.contains_position(id),
                    "The just cached position is not in the cache as expected (contains check)"
                );
                assert!(
                    cache.get_position_mut(id).is_some(),
                    "The just cached position is not in the cache as expected (get check)"
                );
            }
        }

        Ok(cache.get_position_mut(id))
    }

    pub async fn get_position_or_throw<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        id: Address,
    ) -> anyhow::Result<&'a mut Position> {
        self.get_position(cache, chain_id, id)
            .await
            .with_context(|| {
                format!("Could not get position with id {id} in chain with id {chain_id}")
            })?
            .with_context(|| {
                format!("Position with id {id} does not exist in chain with id {chain_id}")
            })
    }

    pub async fn persist_updated_positions(
        &self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        let positions: Vec<&Position> = cache.updated_positions();
        if positions.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            ids: Vec<Address>,
            pool_ids: Vec<Address>,
            owners: Vec<Address>,
            liquidities: Vec<U256>,
            deleteds: Vec<bool>,
        }

        let mut params = Params::default();
        for position in positions {
            params.ids.push(position.id());
            params.pool_ids.push(position.pool_id());
            params.owners.push(position.owner());
            params.liquidities.push(position.liquidity());
            params.deleteds.push(position.deleted());
        }

        self.client
            .execute(
                "UPDATE positions p
                SET
                    liquidity = v.liquidity,
                    deleted = v.deleted,
                    \"owner\" = v.\"owner\"
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::BYTEA[],
                    $3::NUMERIC[],
                    $4::BOOLEAN[],
                    $5::BYTEA[]
                )
                AS v(
                    id,
                    pool_id,
                    liquidity,
                    deleted,
                    \"owner\"
                )
                WHERE p.chain_id = $6
                    AND p.id = v.id
                    AND p.pool_id = v.pool_id",
                &[
                    &params.ids,
                    &params.pool_ids,
                    &params.liquidities,
                    &params.deleteds,
                    &params.owners,
                    &chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update positions in chain with id {} for block {}",
                    chain_id, transaction.block_number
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
                )
                SELECT
                    $1,
                    v.pool_id,
                    v.position_id,
                    $2,
                    $3,
                    v.\"owner\",
                    v.liquidity,
                    v.deleted
                FROM UNNEST(
                    $4::BYTEA[],
                    $5::BYTEA[],
                    $6::BYTEA[],
                    $7::NUMERIC[],
                    $8::BOOLEAN[]
                ) AS v(
                    pool_id,
                    position_id,
                    \"owner\",
                    liquidity,
                    deleted
                )
                ON CONFLICT (
                    chain_id,
                    pool_id,
                    position_id,
                    block_number
                )
                DO UPDATE
                SET
                    \"owner\" = EXCLUDED.\"owner\",
                    liquidity = EXCLUDED.liquidity,
                    deleted = EXCLUDED.deleted,
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &params.pool_ids,
                    &params.ids,
                    &params.owners,
                    &params.liquidities,
                    &params.deleteds,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned positions in chain with id {} at block {}",
                    chain_id, transaction.block_number
                )
            })?;

        Ok(())
    }
}
