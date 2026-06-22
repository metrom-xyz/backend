use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::{constants::U256_1_000_000, types::amm_pool_id::AmmPoolId};

use crate::{
    sui_indexer::cetus::CetusSuiIndexerClient,
    traits::amm::ticks::{
        ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState,
        LiquidityInRange, Tick, TicksAmmDataSource,
    },
};

#[async_trait::async_trait]
impl TicksAmmDataSource for CetusSuiIndexerClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT tick, sqrt_price, snapshot_checkpoint
                FROM pools WHERE chain_id = $1 AND id = $2",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch pool state for pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;

        let snapshot_checkpoint: i64 = row.try_get("snapshot_checkpoint")?;
        if block_number < snapshot_checkpoint {
            anyhow::bail!(
                "Requested block {block_number} for pool {pool_id} is before its snapshot checkpoint {snapshot_checkpoint}"
            );
        }

        // Cetus sqrt prices are Q64.64; the reward engine expects Q64.96.
        let snapshot_sqrt_price_x64: U256 = row.try_get("sqrt_price")?;
        let snapshot_tick: i32 = row.try_get("tick")?;
        let (tick, sqrt_price_x96) = self
            .pool_state_through(pool_id, block_number, snapshot_tick, snapshot_sqrt_price_x64)
            .await?;

        Ok(ConcentratedLiquidityPoolState {
            tick,
            sqrt_price_x96,
        })
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    p.tick AS tick,
                    COALESCE(SUM(pos.liquidity) FILTER (
                        WHERE pos.lower_tick <= p.tick
                            AND pos.upper_tick > p.tick
                            AND pos.liquidity > 0
                    ), 0) AS liquidity
                FROM pools p
                    LEFT JOIN positions pos ON pos.chain_id = p.chain_id
                        AND pos.pool_id = p.id
                WHERE p.chain_id = $1 AND p.id = $2
                GROUP BY p.tick",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch active tick for pool {pool_id} in chain {}",
                    self.chain_id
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
            .query(
                "SELECT idx, SUM(net) AS liquidity_net
                FROM (
                    SELECT lower_tick AS idx, liquidity AS net
                    FROM positions
                    WHERE chain_id = $1 AND pool_id = $2 AND liquidity > 0
                    UNION ALL
                    SELECT upper_tick AS idx, -liquidity AS net
                    FROM positions
                    WHERE chain_id = $1 AND pool_id = $2 AND liquidity > 0
                ) ticks
                WHERE idx >= $3 AND idx <= $4
                GROUP BY idx
                HAVING SUM(net) <> 0",
                &[&self.chain_id, &pool_id, &lower_idx, &upper_idx],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch ticks in range {lower_idx}..{upper_idx} for pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;

        let mut ticks = vec![];
        for row in rows {
            ticks.push(Tick {
                idx: row.try_get("idx")?,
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
        ticks_in_range.sort_by_key(|tick| tick.idx);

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
