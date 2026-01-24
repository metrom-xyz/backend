use alloy::primitives::{U64, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{batch_db::BatchDb, cache::Cache, entities::pool::Pool};

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn create_pool(
        &mut self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        chain_adapter_client: &ChainAdapterClient,
        id: Address,
        token_0: Address,
        token_1: Address,
        fee: U64,
        tick: i64,
        sqrt_price_x64: U256,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(chain_adapter_client, chain_id, vec![token_0, token_1])
            .await
            .context("Could not ensure token 0 and 1 exist in the database")?;

        self.client
            .execute(
                "INSERT INTO pools(
                    chain_id,
                    id,
                    token_0,
                    token_1,
                    fee,
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x64,
                    liquidity
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &id,
                    &token_0,
                    &token_1,
                    &fee,
                    &U256::ZERO,
                    &U256::ZERO,
                    &tick,
                    &sqrt_price_x64,
                    &U256::ZERO,
                ],
            )
            .await?;

        self.client
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_id,
                    block_number,
                    \"timestamp\",
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x64,
                    liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &U256::ZERO,
                    &U256::ZERO,
                    &tick,
                    &sqrt_price_x64,
                    &U256::ZERO,
                ],
            )
            .await?;

        cache.insert_pool(Pool::new(
            id,
            U256::ZERO,
            U256::ZERO,
            tick,
            sqrt_price_x64,
            U256::ZERO,
            true,
        ));

        Ok(())
    }

    pub async fn get_pool<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        id: Address,
    ) -> anyhow::Result<Option<&'a mut Pool>> {
        if !cache.contains_pool(id)
            && let Some(row) = self
                .client
                .query_opt(
                    "SELECT token_0_tvl, token_1_tvl, tick, sqrt_price_x64, liquidity
                    FROM pools
                    WHERE chain_id = $1 AND id = $2",
                    &[&chain_id, &id],
                )
                .await?
        {
            {
                cache.insert_pool(Pool::new(
                    id,
                    row.try_get("token_0_tvl")?,
                    row.try_get("token_1_tvl")?,
                    row.try_get("tick")?,
                    row.try_get("sqrt_price_x64")?,
                    row.try_get("liquidity")?,
                    false,
                ));
            }
        }

        Ok(cache.get_pool_mut(id))
    }

    pub async fn get_pool_or_throw<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        id: Address,
    ) -> anyhow::Result<&'a mut Pool> {
        self.get_pool(cache, chain_id, id)
            .await
            .with_context(|| {
                format!("Could not get pool with address {id} in chain with id {chain_id}")
            })?
            .with_context(|| {
                format!("Pool with address {id} does not exist in chain with id {chain_id}")
            })
    }

    pub async fn persist_updated_pools(
        &self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        let updated_pools = cache.updated_pools();
        if updated_pools.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            ids: Vec<Address>,
            token_0_tvls: Vec<U256>,
            token_1_tvls: Vec<U256>,
            ticks: Vec<i64>,
            sqrt_price_x64s: Vec<U256>,
            liquidities: Vec<U256>,
        }

        let mut params = Params::default();
        for updated_pool in updated_pools {
            params.ids.push(updated_pool.id());
            params.token_0_tvls.push(updated_pool.token_0_tvl());
            params.token_1_tvls.push(updated_pool.token_1_tvl());
            params.ticks.push(updated_pool.tick());
            params.sqrt_price_x64s.push(updated_pool.sqrt_price_x64());
            params.liquidities.push(updated_pool.liquidity());
        }

        self.client
            .execute(
                "UPDATE pools p
                SET
                    token_0_tvl = v.token_0_tvl,
                    token_1_tvl = v.token_1_tvl,
                    tick = v.tick,
                    sqrt_price_x64 = v.sqrt_price_x64,
                    liquidity = v.liquidity
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::NUMERIC[],
                    $3::NUMERIC[],
                    $4::BIGINT[],
                    $5::NUMERIC[],
                    $6::NUMERIC[]
                ) AS v(
                    id,
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x64,
                    liquidity
                )
                WHERE p.chain_id = $7
                    AND p.id = v.id",
                &[
                    &params.ids,
                    &params.token_0_tvls,
                    &params.token_1_tvls,
                    &params.ticks,
                    &params.sqrt_price_x64s,
                    &params.liquidities,
                    &chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update pools in chain with id {} for block {}",
                    chain_id, transaction.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_id,
                    block_number,
                    \"timestamp\",
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x64,
                    liquidity
                )
                SELECT
                    $7,
                    v.pool_id,
                    $8,
                    $9,
                    v.token_0_tvl,
                    v.token_1_tvl,
                    v.tick,
                    v.sqrt_price_x64,
                    v.liquidity
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::NUMERIC[],
                    $3::NUMERIC[],
                    $4::BIGINT[],
                    $5::NUMERIC[],
                    $6::NUMERIC[]
                ) AS v(
                    pool_id,
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x64,
                    liquidity
                )
                ON CONFLICT (chain_id, pool_id, block_number)
                DO UPDATE SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    token_0_tvl = EXCLUDED.token_0_tvl,
                    token_1_tvl = EXCLUDED.token_1_tvl,
                    tick = EXCLUDED.tick,
                    sqrt_price_x64 = EXCLUDED.sqrt_price_x64,
                    liquidity = EXCLUDED.liquidity",
                &[
                    &params.ids,
                    &params.token_0_tvls,
                    &params.token_1_tvls,
                    &params.ticks,
                    &params.sqrt_price_x64s,
                    &params.liquidities,
                    &chain_id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned pools in chain with id {} at block {}",
                    chain_id, transaction.block_number
                )
            })?;

        Ok(())
    }
}
