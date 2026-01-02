use alloy::primitives::{I256, U64, U256};
use anyhow::Context;
use metrom_commons::{constants::U256_1_000_000, types::amm_pool_id::AmmPoolId};
use tokio_postgres::types::Type;

use crate::{
    aptos_indexer::hyperion::HyperionAptosIndexerClient,
    traits::amm::ticks::{
        ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState,
        LiquidityInRange, Tick, TicksAmmDataSource,
    },
};

#[async_trait::async_trait]
impl TicksAmmDataSource for HyperionAptosIndexerClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        let block_number: U64 = block_number
            .try_into()
            .with_context(|| format!("Could not convert block number {block_number} to U64"))?;

        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT DISTINCT ON (pool_id) tick, sqrt_price_x64
                FROM pool_versions
                WHERE chain_id = $1
                    AND pool_id = $2
                    AND block_number <= $3
                ORDER BY pool_id, block_number DESC",
                &[&self.chain_id, &pool_id, &block_number],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch pool state in chain with id {} at block {} for pool with id {}",
                    self.chain_id, block_number, pool_id
                )
            })?;

        let sqrt_price_x64: U256 = row.try_get("sqrt_price_x64")?;
        let sqrt_price_x96 = sqrt_price_x64 << 32;

        Ok(ConcentratedLiquidityPoolState {
            tick: row.try_get("tick")?,
            sqrt_price_x96,
        })
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT tick, liquidity
                FROM pool_versions
                WHERE chain_id = $1 AND pool_id = $2
                ORDER BY block_number DESC
                LIMIT 1",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch pool active tick in chain with id {} for pool with id {}",
                    self.chain_id, pool_id
                )
            })?;

        Ok(ActiveTick {
            idx: row.try_get("tick")?,
            liquidity: row.try_get("liquidity")?,
        })
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<Vec<Tick>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT DISTINCT ON (pool_id) tick_id, liquidity_net
                FROM tick_versions
                WHERE chain_id = $1
                    AND pool_id = $2
                    AND tick_id >= $3
                    AND tick_id <= $4
                    AND liquidity_net <> 0
                ORDER BY pool_id, block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&lower_idx, Type::INT4),
                    (&upper_idx, Type::INT4),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch tick in range {} to {} in chain with id {} for pool with id {}",
                    lower_idx, upper_idx, self.chain_id, pool_id
                )
            })?;

        let mut ticks = vec![];
        for row in rows {
            ticks.push(Tick {
                idx: row.try_get("tick_id")?,
                liquidity_net: row.try_get("liquidity_net")?,
            });
        }

        Ok(ticks)
    }

    async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<ActiveTickAndLiquidityInRange> {
        let active_tick = self.fetch_pool_active_tick(pool_id).await?;

        let (lower_range_idx, upper_range_idx) = if active_tick.idx <= lower_idx {
            (active_tick.idx, upper_idx)
        } else if active_tick.idx >= upper_idx {
            (lower_idx, active_tick.idx)
        } else {
            (lower_idx, upper_idx)
        };

        let mut ticks_in_range = self
            .fetch_pool_ticks_in_range(pool_id, lower_range_idx, upper_range_idx)
            .await?;

        ticks_in_range.sort_by_key(|t| t.idx);

        let (lower_ticks, upper_ticks): (Vec<Tick>, Vec<Tick>) = ticks_in_range
            .into_iter()
            .filter(|tick| tick.idx != active_tick.idx)
            .partition(|tick| tick.idx < active_tick.idx);

        let mut liquidity_in_range = I256::ZERO;
        let mut previous_tick_active_liquidity: I256 = active_tick.liquidity.try_into()?;

        for tick in upper_ticks.into_iter() {
            let current_tick_active_liquidity = previous_tick_active_liquidity + tick.liquidity_net;
            liquidity_in_range += current_tick_active_liquidity;
            previous_tick_active_liquidity = current_tick_active_liquidity;
        }

        // reset the previous tick liquidity
        let mut previous_tick_active_liquidity: I256 = active_tick.liquidity.try_into()?;
        let mut previous_tick_liquidity_net = I256::ZERO;

        for tick in lower_ticks.into_iter().rev() {
            let current_tick_active_liquidity =
                previous_tick_active_liquidity - previous_tick_liquidity_net;
            liquidity_in_range += current_tick_active_liquidity;
            previous_tick_active_liquidity = current_tick_active_liquidity;
            previous_tick_liquidity_net = tick.liquidity_net;
        }

        let liquidity_in_range: U256 = liquidity_in_range.try_into()?;

        let original_range = (upper_idx - lower_idx) as f64;
        let new_range = (upper_range_idx - lower_range_idx) as f64;
        let scaling_factor: U256 = (original_range / new_range * 1_000_000.0)
            .trunc()
            .try_into()?;

        Ok(ActiveTickAndLiquidityInRange {
            active_tick,
            liquidity_in_range: LiquidityInRange {
                from: lower_idx,
                to: upper_idx,
                liquidity: liquidity_in_range * scaling_factor / U256_1_000_000,
            },
        })
    }
}
