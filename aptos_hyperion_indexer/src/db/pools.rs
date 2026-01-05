use std::sync::Arc;

use alloy::primitives::{U64, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::{types::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use super::Db;

pub struct PoolToken {
    pub address: Address,
    pub tvl: U256,
}

pub struct Pool {
    pub id: Address,
    pub token_a: PoolToken,
    pub token_b: PoolToken,
    pub tick: i32,
    pub sqrt_price_x64: U256,
    pub liquidity: U256,
}

impl Db {
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pool(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        chain_adapter_client: Arc<ChainAdapterClient>,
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

        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO pools(chain_id, id, token_a, token_b, fee)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &id, &token_a, &token_b, &fee],
            )
            .await?;

        self.pool
            .get()
            .await?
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
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT
                    p.token_a AS token_a_address,
                    p.token_b AS token_b_address,
                    pv.token_a_tvl,
                    pv.token_b_tvl,
                    pv.tick,
                    pv.sqrt_price_x64,
                    pv.liquidity
                FROM pools p 
                    JOIN pool_versions pv ON p.chain_id = pv.chain_id
                        AND p.id = pv.pool_id
                WHERE pv.chain_id = $1 AND pv.pool_id = $2
                ORDER BY pv.block_number DESC
                LIMIT 1",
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
            token_a: PoolToken {
                address: row.try_get("token_a_address")?,
                tvl: row.try_get("token_a_tvl")?,
            },
            token_b: PoolToken {
                address: row.try_get("token_b_address")?,
                tvl: row.try_get("token_b_tvl")?,
            },
            tick: row.try_get("tick")?,
            sqrt_price_x64: row.try_get("sqrt_price_x64")?,
            liquidity: row.try_get("liquidity")?,
        })
    }

    pub async fn update_pool(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        pool: Pool,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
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
                    &pool.token_a.tvl,
                    &pool.token_b.tvl,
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
