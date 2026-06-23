use alloy::primitives::{U64, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    amm_pool_id::AmmPoolId,
    positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
};
use tokio_postgres::types::Type;

use crate::{
    aptos_indexer::thala::ThalaAptosIndexerClient,
    traits::{
        DataSource, Update, amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        }
    },
};

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for ThalaAptosIndexerClient {
    fn supports_jit_indexing(&self) -> bool {
        false
    }

    async fn register_jit_indexing_task(
        &self,
        _pool_id: AmmPoolId,
        _campaign_id: alloy::primitives::B256,
        _from_time: NaiveDateTime,
        _to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        anyhow::bail!("This data source does not support JIT indexing")
    }

    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let block_number: U64 = block_number
            .try_into()
            .with_context(|| format!("Could not convert block number {block_number} to U64"))?;

        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    t0.id AS t0_address,
                    t0.decimals AS t0_decimals,
                    t1.id AS t1_address,
                    t1.decimals AS t1_decimals,
                    pv.tick,
                    pv.sqrt_price_x64
                FROM pool_versions pv
                    JOIN pools p ON p.chain_id = pv.chain_id
                        AND p.id = pv.pool_id
                    JOIN tokens t0 ON t0.chain_id = p.chain_id
                        AND t0.id = p.token_0
                    JOIN tokens t1 ON t1.chain_id = p.chain_id
                        AND t1.id = p.token_1
                WHERE pv.chain_id = $1
                    AND pv.pool_id = $2
                    AND pv.block_number <= $3
                ORDER BY pv.block_number DESC
                LIMIT 1",
                &[&self.chain_id, &pool_id, &block_number],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch concentrated pool state in chain with id {} at block {}",
                    self.chain_id, block_number
                )
            })?;

        let sqrt_price_x64: U256 = row.try_get("sqrt_price_x64")?;
        let sqrt_price_x96 = sqrt_price_x64 << 32;

        let tick: i64 = row.try_get("tick")?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: row.try_get("t0_address")?,
                decimals: row.try_get("t0_decimals")?,
            },
            token1: TokenAddressWithDecimals {
                address: row.try_get("t1_address")?,
                decimals: row.try_get("t1_decimals")?,
            },
            tick: tick as i32,
            sqrt_price_x96,
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let block_number: U64 = block_number
            .try_into()
            .with_context(|| format!("Could not convert block number {block_number} to U64"))?;

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT DISTINCT ON (pv.position_id)
                    pv.position_id,
                    p.lower_tick,
                    p.upper_tick,
                    p.owner,
                    pv.liquidity
                FROM position_versions pv JOIN positions p
                    ON p.chain_id = pv.chain_id
                        AND p.id = pv.position_id
                WHERE pv.chain_id = $1
                    AND pv.pool_id = $2
                    AND pv.block_number <= $3
                    AND pv.liquidity > 0
                ORDER BY pv.position_id, pv.block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&block_number, Type::NUMERIC),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch positions in chain with id {} at block {}",
                    self.chain_id, block_number
                )
            })?;

        let mut positions = vec![];
        for row in rows {
            let id: Vec<u8> = row.try_get("position_id")?;
            let lower_tick: i64 = row.try_get("lower_tick")?;
            let upper_tick: i64 = row.try_get("upper_tick")?;

            positions.push(ConcentratedAmmPoolLiquidityPosition {
                id: id.into(),
                owner: row.try_get("owner")?,
                liquidity: row.try_get("liquidity")?,
                lower_tick: lower_tick as i32,
                upper_tick: upper_tick as i32,
                tokenized_vault_id: None,
            });
        }

        Ok(positions.into())
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        _: AmmPoolId,
        _: NaiveDateTime,
        _: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        anyhow::bail!("Thala data source does not support real-time events procesing");
    }

    async fn pool_ready(
        &self,
        _pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool> {
        self.ready(timestamp).await
    }
}
