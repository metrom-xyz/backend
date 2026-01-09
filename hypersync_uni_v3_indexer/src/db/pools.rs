use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::utils::{EventData, native_u64_to_wrapped_u64};

use super::Db;

pub struct PoolToken {
    pub tvl: U256,
}

pub struct Pool {
    pub id: Address,
    pub token_0: PoolToken,
    pub token_1: PoolToken,
    pub fee: i32,
    pub tick: i32,
    pub sqrt_price_x96: U256,
    pub liquidity: U256,
}

impl Db {
    pub async fn get_all_pool_addresses(&self, chain_id: i32) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT DISTINCT(id) AS id FROM pools WHERE chain_id = $1;",
                &[&chain_id],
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
        chain_id: i32,
        event_data: &EventData,
        chain_adapter_client: Arc<ChainAdapterClient>,
        address: Address,
        token_0: Address,
        token_1: Address,
        fee: U256,
        tick: i32,
        sqrt_price_x96: U256,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(chain_adapter_client, chain_id, vec![token_0, token_1])
            .await
            .context("Could not ensure token 0 and 1 exist in the database")?;

        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO pools(chain_id, id, token_0, token_1, fee)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &address, &token_0, &token_1, &fee],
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
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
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

    pub async fn get_pool_or_throw(&self, chain_id: i32, id: Address) -> anyhow::Result<Pool> {
        let row = self
            .pool
            .get()
            .await?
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
            token_0: PoolToken {
                tvl: row.try_get("token_0_tvl")?,
            },
            token_1: PoolToken {
                tvl: row.try_get("token_1_tvl")?,
            },
            fee: row.try_get("fee")?,
            tick: row.try_get("tick")?,
            sqrt_price_x96: row.try_get("sqrt_price_x96")?,
            liquidity: row.try_get("liquidity")?,
        })
    }

    pub async fn update_pool(
        &self,
        chain_id: i32,
        event_data: &EventData,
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
                    &chain_id,
                    &pool.id,
                    &native_u64_to_wrapped_u64(event_data.block_number)?,
                    &event_data.timestamp,
                    &pool.token_0.tvl,
                    &pool.token_1.tvl,
                    &pool.tick,
                    &pool.sqrt_price_x96,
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
