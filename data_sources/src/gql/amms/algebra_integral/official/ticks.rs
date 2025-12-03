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

use crate::{
    gql::{algebra_integral_amm_official_subgraph_schema as schema, utils::serde_i256_to_i32},
    traits::amm::ticks::{
        ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState,
        LiquidityInRange, Tick, TicksAmmDataSource,
    },
};

use super::AlgebraIntegralOfficialSubgraphClient;

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Tick"
)]
pub struct SubgraphTick {
    pub tick_idx: SerdeI256,
    pub liquidity_net: SerdeI256,
}

// pool tick at block query structs

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Pool"
)]
struct PoolStateAtBlock {
    tick: SerdeI256,
    sqrt_price: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolStateAtBlockVariables {
    block: i32,
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Query",
    variables = "PoolStateAtBlockVariables"
)]
struct PoolStateAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolStateAtBlock>,
}

// current tick query structs

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Pool"
)]
struct SubgraphPool {
    tick: SerdeI256,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolTickVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Query",
    variables = "PoolTickVariables"
)]
struct PoolTickQuery {
    #[arguments(id: $pool)]
    pool: Option<SubgraphPool>,
}

// ticks in range query

#[derive(QueryVariables, Debug)]
struct PoolTicksInRangeVariables {
    pool: Option<String>,
    lower_idx: Option<SerdeI256>,
    upper_idx: Option<SerdeI256>,
    liquidity_net_not: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Query",
    variables = "PoolTicksInRangeVariables"
)]
struct PoolTicksInRangeQuery {
    #[arguments(
        first: 1000,
        where: {
            pool: $pool,
            tickIdx_gte: $lower_idx,
            tickIdx_lte: $upper_idx,
            liquidityNet_not: $liquidity_net_not
        }
    )]
    ticks: Vec<SubgraphTick>,
}

#[async_trait::async_trait]
impl TicksAmmDataSource for AlgebraIntegralOfficialSubgraphClient {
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
            .await?
            .pool
            .with_context(|| format!("No pool {pool}"))?;

        Ok(ConcentratedLiquidityPoolState {
            tick: serde_i256_to_i32(state.tick)?,
            sqrt_price_x96: state.sqrt_price.0,
        })
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        let pool = self
            .client
            .query(PoolTickQuery::build(PoolTickVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool;

        if let Some(pool) = pool {
            Ok(ActiveTick {
                idx: serde_i256_to_i32(pool.tick)?,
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
        let lower_idx: I256 = lower_idx
            .try_into()
            .with_context(|| format!("Could not convert lower tick {lower_idx} to I256"))?;
        let upper_idx: I256 = lower_idx
            .try_into()
            .with_context(|| format!("Could not convert lower tick {upper_idx} to I256"))?;

        let subgraph_ticks = self
            .client
            .query(PoolTicksInRangeQuery::build(PoolTicksInRangeVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
                lower_idx: Some(SerdeI256(lower_idx)),
                upper_idx: Some(SerdeI256(upper_idx)),
                liquidity_net_not: Some(SerdeI256(I256::ZERO)),
            }))
            .await?
            .ticks;

        let mut ticks = Vec::with_capacity(subgraph_ticks.len());
        for subgraph_tick in subgraph_ticks.into_iter() {
            ticks.push(Tick {
                idx: serde_i256_to_i32(subgraph_tick.tick_idx)?,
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
