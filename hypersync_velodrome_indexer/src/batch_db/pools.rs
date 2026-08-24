use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{cache::Cache, entities::pool::Pool, utils::native_u64_to_wrapped_u64};

use super::BatchDb;

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn create_pool(
        &self,
        cache: &mut Cache,
        event: &ProcessableEvent,
        address: Address,
        token_0: Address,
        token_1: Address,
        fee: i32,
        tick: i32,
        sqrt_price_x96: U256,
    ) -> anyhow::Result<()> {
        self.client
            .execute(
                "INSERT INTO pools(
                    chain_id,
                    \"address\",
                    token_0,
                    token_1,
                    fee,
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                ON CONFLICT DO NOTHING",
                &[
                    &self.chain_id,
                    &address,
                    &token_0,
                    &token_1,
                    &fee,
                    &U256::ZERO,
                    &U256::ZERO,
                    &tick,
                    &sqrt_price_x96,
                    &U256::ZERO,
                ],
            )
            .await?;

        self.client
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_address,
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
                    &native_u64_to_wrapped_u64(event.block_number)?,
                    &event.timestamp,
                    &U256::ZERO,
                    &U256::ZERO,
                    &tick,
                    &sqrt_price_x96,
                    &U256::ZERO,
                ],
            )
            .await?;

        cache.insert_pool(Pool::new(
            address,
            fee,
            I256::ZERO,
            I256::ZERO,
            tick,
            sqrt_price_x96,
            I256::ZERO,
            true,
        ));

        Ok(())
    }

    pub async fn get_pool<'a>(
        &self,
        cache: &'a mut Cache,
        address: Address,
    ) -> anyhow::Result<Option<&'a mut Pool>> {
        if !cache.contains_pool(address) {
            let row = self
                .client
                .query_opt(
                    "SELECT
                        fee,
                        token_0_tvl,
                        token_1_tvl,
                        tick,
                        sqrt_price_x96,
                        liquidity
                    FROM pools
                    WHERE chain_id = $1 AND \"address\" = $2",
                    &[&self.chain_id, &address],
                )
                .await?;

            let Some(row) = row else {
                return Ok(None);
            };

            cache.insert_pool(Pool::new(
                address,
                row.try_get("fee")?,
                row.try_get("token_0_tvl")?,
                row.try_get("token_1_tvl")?,
                row.try_get("tick")?,
                row.try_get("sqrt_price_x96")?,
                row.try_get("liquidity")?,
                false,
            ));
        }

        Ok(Some(cache.get_pool_mut(address).unwrap()))
    }

    pub async fn get_pool_or_throw<'a>(
        &self,
        cache: &'a mut Cache,
        address: Address,
    ) -> anyhow::Result<&'a mut Pool> {
        self.get_pool(cache, address).await?.with_context(|| {
            format!(
                "Could not find pool in chain with id {} at address {} in the database",
                self.chain_id, address
            )
        })
    }

    pub async fn persist_updated_pools(
        &self,
        cache: &mut Cache,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let updated_pools = cache.updated_pools();
        if updated_pools.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            addresses: Vec<Address>,
            token_0_tvls: Vec<I256>,
            token_1_tvls: Vec<I256>,
            ticks: Vec<i32>,
            sqrt_price_x96s: Vec<U256>,
            liquidities: Vec<I256>,
        }

        let mut params = Params::default();
        for updated_pool in updated_pools {
            params.addresses.push(updated_pool.address());
            params.token_0_tvls.push(updated_pool.token_0_tvl());
            params.token_1_tvls.push(updated_pool.token_1_tvl());
            params.ticks.push(updated_pool.tick());
            params.sqrt_price_x96s.push(updated_pool.sqrt_price_x96());
            params.liquidities.push(updated_pool.liquidity());
        }

        self.client
            .execute(
                "UPDATE pools p
                SET
                    token_0_tvl = v.token_0_tvl,
                    token_1_tvl = v.token_1_tvl,
                    tick = v.tick,
                    sqrt_price_x96 = v.sqrt_price_x96,
                    liquidity = v.liquidity
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::NUMERIC[],
                    $3::NUMERIC[],
                    $4::INT[],
                    $5::NUMERIC[],
                    $6::NUMERIC[]
                ) AS v(
                    \"address\",
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                )
                WHERE p.chain_id = $7
                    AND p.\"address\" = v.\"address\"",
                &[
                    &params.addresses,
                    &params.token_0_tvls,
                    &params.token_1_tvls,
                    &params.ticks,
                    &params.sqrt_price_x96s,
                    &params.liquidities,
                    &self.chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update pools in chain with id {} for block {}",
                    self.chain_id, event.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_address,
                    block_number,
                    \"timestamp\",
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                )
                SELECT
                    $7,
                    v.pool_address,
                    $8,
                    $9,
                    v.token_0_tvl,
                    v.token_1_tvl,
                    v.tick,
                    v.sqrt_price_x96,
                    v.liquidity
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::NUMERIC[],
                    $3::NUMERIC[],
                    $4::INT[],
                    $5::NUMERIC[],
                    $6::NUMERIC[]
                ) AS v(
                    pool_address,
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                )
                ON CONFLICT (chain_id, pool_address, block_number)
                DO UPDATE SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    token_0_tvl = EXCLUDED.token_0_tvl,
                    token_1_tvl = EXCLUDED.token_1_tvl,
                    tick = EXCLUDED.tick,
                    sqrt_price_x96 = EXCLUDED.sqrt_price_x96,
                    liquidity = EXCLUDED.liquidity",
                &[
                    &params.addresses,
                    &params.token_0_tvls,
                    &params.token_1_tvls,
                    &params.ticks,
                    &params.sqrt_price_x96s,
                    &params.liquidities,
                    &self.chain_id,
                    &native_u64_to_wrapped_u64(event.block_number)?,
                    &event.timestamp,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned pools in chain with id {} at block {}",
                    self.chain_id, event.block_number
                )
            })?;

        Ok(())
    }
}
