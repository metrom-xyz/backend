use alloy::primitives::{U64, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::db::BatchDb;

pub struct Pool {
    id: Address,
    token_a_tvl: U256,
    token_b_tvl: U256,
    tick: i32,
    sqrt_price_x64: U256,
    liquidity: U256,
    updated: bool,
}

impl Pool {
    pub fn update_token_a_tvl(&mut self, token_a_tvl: U256) {
        if self.token_a_tvl != token_a_tvl {
            self.updated = true;
            self.token_a_tvl = token_a_tvl;
        }
    }

    pub fn update_token_b_tvl(&mut self, token_b_tvl: U256) {
        if self.token_b_tvl != token_b_tvl {
            self.updated = true;
            self.token_b_tvl = token_b_tvl;
        }
    }

    pub fn update_tick(&mut self, tick: i32) {
        if self.tick != tick {
            self.updated = true;
            self.tick = tick;
        }
    }

    pub fn update_sqrt_price_x64(&mut self, sqrt_price_x64: U256) {
        if self.sqrt_price_x64 != sqrt_price_x64 {
            self.updated = true;
            self.sqrt_price_x64 = sqrt_price_x64;
        }
    }

    pub fn update_liquidity(&mut self, liquidity: U256) {
        if self.liquidity != liquidity {
            self.updated = true;
            self.liquidity = liquidity;
        }
    }
}

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pool(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        chain_adapter_client: &ChainAdapterClient,
        id: Address,
        token_a: Address,
        token_b: Address,
        fee: U64,
        tick: i32,
        sqrt_price_x64: U256,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(chain_adapter_client, chain_id, vec![token_a, token_b])
            .await
            .context("Could not ensure token a and b exist in the database")?;

        self.client
            .execute(
                "INSERT INTO pools(
                    chain_id,
                    id,
                    token_a,
                    token_b,
                    fee,
                    token_a_tvl,
                    token_b_tvl,
                    tick,
                    sqrt_price_x64,
                    liquidity
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &id,
                    &token_a,
                    &token_b,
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
                    token_a_tvl,
                    token_b_tvl,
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

        Ok(())
    }

    pub async fn get_pool_or_throw(&self, chain_id: i32, id: Address) -> anyhow::Result<Pool> {
        let row = self
            .client
            .query_opt(
                "SELECT token_a_tvl, token_b_tvl, tick, sqrt_price_x64, liquidity
                FROM pools
                WHERE chain_id = $1 AND pool_id = $2",
                &[&chain_id, &id],
            )
            .await?;

        let row = match row {
            Some(row) => row,
            None => {
                anyhow::bail!(
                    "Could not find pool in chain with id {chain_id} with id {id} in the database"
                );
            }
        };

        Ok(Pool {
            id,
            token_a_tvl: row.try_get("token_a_tvl")?,
            token_b_tvl: row.try_get("token_b_tvl")?,
            tick: row.try_get("tick")?,
            sqrt_price_x64: row.try_get("sqrt_price_x64")?,
            liquidity: row.try_get("liquidity")?,
            updated: false,
        })
    }

    pub async fn update_pool(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool: Pool,
    ) -> anyhow::Result<()> {
        if !pool.updated {
            return Ok(());
        }

        self.client
            .execute(
                "UPDATE pools
                SET
                    token_a_tvl = $1,
                    token_b_tvl = $2,
                    tick = $3,
                    sqrt_price_x64 = $4,
                    liquidity = $5
                WHERE chain_id = $6 AND id = $7",
                &[
                    &pool.token_a_tvl,
                    &pool.token_b_tvl,
                    &pool.tick,
                    &pool.sqrt_price_x64,
                    &pool.liquidity,
                    &chain_id,
                    &pool.id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update pool with id {} in chain with id {}",
                    pool.id, chain_id
                )
            })?;

        self.client
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_id,
                    block_number,
                    \"timestamp\",
                    token_a_tvl,
                    token_b_tvl,
                    tick,
                    sqrt_price_x64,
                    liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                ON CONFLICT (chain_id, pool_id, block_number)
                DO UPDATE
                SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    token_a_tvl = EXCLUDED.token_a_tvl,
                    token_b_tvl = EXCLUDED.token_b_tvl,
                    tick = EXCLUDED.tick,
                    sqrt_price_x64 = EXCLUDED.sqrt_price_x64,
                    liquidity = EXCLUDED.liquidity",
                &[
                    &chain_id,
                    &pool.id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &pool.token_a_tvl,
                    &pool.token_b_tvl,
                    &pool.tick,
                    &pool.sqrt_price_x64,
                    &pool.liquidity,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not update pool with id {} in chain with id {}",
                    pool.id, chain_id
                )
            })?;

        Ok(())
    }
}
