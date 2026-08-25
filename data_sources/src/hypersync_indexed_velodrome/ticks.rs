use anyhow::Context;
use metrom_commons::types::amm_pool_id::AmmPoolId;

use crate::{
    hypersync_indexed_velodrome::HypersyncIndexedVelodromeClient,
    traits::amm::ticks::{
        ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState, Tick,
        TicksAmmDataSource,
    },
};

/// Everything below `fetch_pool_state_at_block` is asked about arbitrary pools,
/// including ones no campaign has ever targeted. The JIT indexer only ever holds
/// pools with an active campaign, so for anything else its tick table is not
/// merely stale, it is empty — and an empty tick table answers "no liquidity"
/// indistinguishably from the truth. Refusing is the only honest option, and it
/// is harmless: callers fan these out across every tick capable dex and quietly
/// drop the sources that cannot answer.
const UNSUPPORTED: &str = "Indexed Velodrome data source cannot serve tick ranges: the JIT indexer \
                           only holds pools with an active campaign";

#[async_trait::async_trait]
impl TicksAmmDataSource for HypersyncIndexedVelodromeClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        self.enforce_indexed_through(pool_id, block_number).await?;

        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT tick, sqrt_price_x96
                FROM pool_versions
                WHERE chain_id = $1 AND pool_address = $2 AND block_number <= $3
                ORDER BY block_number DESC
                LIMIT 1",
                &[
                    &self.chain_id,
                    &pool_id,
                    &Self::block_number_param(block_number)?,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch state for pool {pool_id} on chain {} at block {block_number}",
                    self.chain_id
                )
            })?;

        Ok(ConcentratedLiquidityPoolState {
            tick: row.try_get("tick")?,
            sqrt_price_x96: row.try_get("sqrt_price_x96")?,
        })
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        anyhow::bail!("{UNSUPPORTED} (pool {pool_id}, chain {})", self.chain_id)
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        _: i32,
        _: i32,
    ) -> anyhow::Result<Vec<Tick>> {
        anyhow::bail!("{UNSUPPORTED} (pool {pool_id}, chain {})", self.chain_id)
    }

    async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool_id: AmmPoolId,
        _: i32,
        _: i32,
    ) -> anyhow::Result<ActiveTickAndLiquidityInRange> {
        anyhow::bail!("{UNSUPPORTED} (pool {pool_id}, chain {})", self.chain_id)
    }
}
