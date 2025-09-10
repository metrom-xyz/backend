use alloy::{
    hex::ToHexExt,
    primitives::{I256, U256},
};
use anyhow::Context;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        amm_pool_id::AmmPoolId,
        serde::{SerdeI256, SerdeU256},
    },
};
use tracing::Instrument;

use crate::{
    subgraphs::velodrome_amm_subgraph_schema as schema,
    traits::amm::ticks::{
        ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState,
        LiquidityInRange, Tick, TicksAmmDataSource,
    },
};

use super::VelodromeSubgraphClient;

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "Tick")]
pub struct SubgraphTick {
    pub idx: i32,
    pub liquidity_net: SerdeI256,
}

// pool tick at block query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "ConcentratedPool")]
struct PoolStateAtBlock {
    tick: i32,
    sqrt_price_x96: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolStateAtBlockVariables {
    block: i32,
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolStateAtBlockVariables"
)]
struct PoolStateAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    concentrated_pool: Option<PoolStateAtBlock>,
}

// current tick query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "ConcentratedPool")]
struct SubgraphPool {
    tick: i32,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolTickVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickVariables"
)]
struct PoolTickQuery {
    #[arguments(id: $pool)]
    concentrated_pool: Option<SubgraphPool>,
}

// ticks in range query

#[derive(QueryVariables, Debug)]
struct PoolTicksInRangeVariables {
    pool: Option<String>,
    lower_idx: Option<i32>,
    upper_idx: Option<i32>,
    liquidity_net_not: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTicksInRangeVariables"
)]
struct PoolTicksInRangeQuery {
    #[arguments(
        first: 1000,
        where: {
            pool: $pool,
            idx_gte: $lower_idx,
            idx_lte: $upper_idx,
            liquidityNet_not: $liquidity_net_not
        }
    )]
    ticks: Vec<SubgraphTick>,
}

#[async_trait::async_trait]
impl TicksAmmDataSource for VelodromeSubgraphClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        let pool = pool_id.encode_hex_with_prefix();

        let state = self
            .client
            .query(PoolStateAtBlockQuery::build(PoolStateAtBlockVariables {
                block: block_number as i32,
                pool: pool.clone().into(),
            }))
            .in_current_span()
            .await?
            .concentrated_pool
            .with_context(|| format!("No pool {pool}"))?;

        Ok(ConcentratedLiquidityPoolState {
            tick: state.tick,
            sqrt_price_x96: state.sqrt_price_x96.0,
        })
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        let pool = self
            .client
            .query(PoolTickQuery::build(PoolTickVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
            }))
            .await?
            .concentrated_pool;

        if let Some(pool) = pool {
            Ok(ActiveTick {
                idx: pool.tick,
                liquidity: pool.liquidity.0,
            })
        } else {
            Err(anyhow::anyhow!("No pool with id {pool_id}"))
        }
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<Vec<Tick>> {
        let subgraph_ticks = self
            .client
            .query(PoolTicksInRangeQuery::build(PoolTicksInRangeVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
                lower_idx: Some(lower_idx),
                upper_idx: Some(upper_idx),
                liquidity_net_not: Some(SerdeI256(I256::ZERO)),
            }))
            .await?
            .ticks;

        let mut ticks = Vec::with_capacity(subgraph_ticks.len());
        for subgraph_tick in subgraph_ticks.into_iter() {
            ticks.push(Tick {
                idx: subgraph_tick.idx,
                liquidity_net: subgraph_tick.liquidity_net.0,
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
