use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_commons::types::address::Address;

use crate::{cache::Cache, entities::tick::Tick};

use super::BatchDb;

impl BatchDb {
    pub async fn get_or_create_tick<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool_id: Address,
        id: i64,
    ) -> anyhow::Result<&'a mut Tick> {
        if !cache.contains_tick(pool_id, id) {
            let tick = if let Some(row) = self
                .client
                .query_opt(
                    "SELECT liquidity_gross, liquidity_net
                    FROM ticks
                    WHERE chain_id = $1 AND pool_id = $2 AND id = $3",
                    &[&chain_id, &pool_id, &id],
                )
                .await?
            {
                Tick::new(
                    id,
                    pool_id,
                    row.try_get("liquidity_gross")?,
                    row.try_get("liquidity_net")?,
                    false,
                )
            } else {
                self.client
                    .execute(
                        "INSERT INTO ticks(
                            chain_id,
                            pool_id,
                            id,
                            liquidity_gross,
                            liquidity_net
                        ) VALUES ($1, $2, $3, 0, 0)",
                        &[&chain_id, &pool_id, &id],
                    )
                    .await?;

                self.client
                    .execute(
                        "INSERT INTO tick_versions(
                            chain_id,
                            pool_id,
                            tick_id,
                            block_number,
                            \"timestamp\",
                            liquidity_gross,
                            liquidity_net
                        ) VALUES ($1, $2, $3, $4, $5, 0, 0)
                        ON CONFLICT (chain_id, pool_id, tick_id, block_number)
                        DO NOTHING",
                        &[
                            &chain_id,
                            &pool_id,
                            &id,
                            &native_u64_to_wrapped_u64(transaction.block_number)?,
                            &transaction.timestamp,
                        ],
                    )
                    .await?;

                Tick::new(id, pool_id, U256::ZERO, I256::ZERO, true)
            };

            cache.insert_tick(tick);
        }

        Ok(cache.get_tick_mut(pool_id, id).unwrap())
    }

    pub async fn persist_updated_ticks(
        &self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        let updated_ticks = cache.updated_ticks();
        if updated_ticks.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            pool_ids: Vec<Address>,
            ids: Vec<i64>,
            liquidity_grosses: Vec<U256>,
            liquidity_nets: Vec<I256>,
        }

        let mut params = Params::default();
        for updated_tick in updated_ticks {
            params.pool_ids.push(updated_tick.pool_id());
            params.ids.push(updated_tick.id());
            params
                .liquidity_grosses
                .push(updated_tick.liquidity_gross());
            params.liquidity_nets.push(updated_tick.liquidity_net());
        }

        self.client
            .execute(
                "UPDATE ticks t
                SET
                    liquidity_gross = v.liquidity_gross,
                    liquidity_net = v.liquidity_net
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::BIGINT[],
                    $3::NUMERIC[],
                    $4::NUMERIC[]
                ) AS v(
                    pool_id,
                    id,
                    liquidity_gross,
                    liquidity_net
                )
                WHERE t.chain_id = $5
                    AND t.pool_id = v.pool_id
                    AND t.id = v.id",
                &[
                    &params.pool_ids,
                    &params.ids,
                    &params.liquidity_grosses,
                    &params.liquidity_nets,
                    &chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update ticks in chain with id {} for block {}",
                    chain_id, transaction.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO tick_versions(
                    chain_id,
                    pool_id,
                    tick_id,
                    block_number,
                    \"timestamp\",
                    liquidity_gross,
                    liquidity_net
                )
                SELECT
                    $1,
                    v.pool_id,
                    v.tick_id,
                    $2,
                    $3,
                    v.liquidity_gross,
                    v.liquidity_net
                FROM UNNEST(
                    $4::BYTEA[],
                    $5::BIGINT[],
                    $6::NUMERIC[],
                    $7::NUMERIC[]
                ) AS v(
                    pool_id,
                    tick_id,
                    liquidity_gross,
                    liquidity_net
                )
                ON CONFLICT (chain_id, pool_id, tick_id, block_number)
                DO UPDATE
                SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    liquidity_gross = EXCLUDED.liquidity_gross,
                    liquidity_net = EXCLUDED.liquidity_net",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &params.pool_ids,
                    &params.ids,
                    &params.liquidity_grosses,
                    &params.liquidity_nets,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned ticks in chain with id {} at block {}",
                    chain_id, transaction.block_number
                )
            })?;

        Ok(())
    }
}
