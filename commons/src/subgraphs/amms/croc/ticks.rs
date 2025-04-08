use alloy::primitives::{I256, U256};
use anyhow::Context;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    subgraphs::{
        amms::{
            ActiveTick, ActiveTickAndLiquidityInRange, LiquidityInRange, Tick,
            TicksAmmSubgraphClient,
        },
        croc_amm_subgraph_schema as schema, SerdeI256, SerdeU256,
    },
    types::amm_pool_id::AmmPoolId,
};

use super::CrocSubgraphClient;

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Tick")]
pub struct SubgraphTick {
    pub idx: i32,
    pub liquidity_net: SerdeI256,
}

// pool tick at block query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Pool")]
struct PoolTickAtBlock {
    tick: i32,
}

#[derive(QueryVariables, Debug)]
struct PoolTickAtBlockVariables {
    block: i32,
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickAtBlockVariables"
)]
struct PoolTickAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolTickAtBlock>,
}

// current tick query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPool {
    tick: i32,
    concentrated_liquidity: SerdeU256,
    ambient_liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolTickVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickVariables"
)]
struct PoolTickQuery {
    #[arguments(id: $pool)]
    pool: Option<SubgraphPool>,
}

// ticks just outside range query

#[derive(QueryVariables, Debug)]
struct PoolLowerTickVariables {
    pool: Option<String>,
    lower_idx: Option<i32>,
    liquidity_net_not: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolLowerTickVariables"
)]
struct PoolLowerTickQuery {
    #[arguments(
        first: 1,
        orderBy: idx,
        orderDirection: desc,
        where: {
            pool: $pool,
            idx_lt: $lower_idx,
            liquidityNet_not: $liquidity_net_not
        }
    )]
    ticks: Vec<SubgraphTick>,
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
    schema = "croc-amm-subgraph",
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
impl TicksAmmSubgraphClient for CrocSubgraphClient {
    async fn fetch_pool_tick_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<i32> {
        let pool = pool_id.encode_hex_with_prefix();

        Ok(self
            .client
            .query(PoolTickAtBlockQuery::build(PoolTickAtBlockVariables {
                block: block_number as i32,
                pool: pool.clone().into(),
            }))
            .in_current_span()
            .await?
            .pool
            .with_context(|| format!("No pool {pool}"))?
            .tick)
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
                idx: pool.tick,
                liquidity: pool.concentrated_liquidity.0 + pool.ambient_liquidity.0,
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
        let pool = self
            .client
            .query(PoolTickQuery::build(PoolTickVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool;

        if pool.is_none() {
            return Err(anyhow::anyhow!("No pool with id {pool_id}"));
        }

        let pool = pool.unwrap();

        let active_tick = ActiveTick {
            idx: pool.tick,
            liquidity: pool.concentrated_liquidity.0,
        };

        let (lower_range_idx, upper_range_idx) = if active_tick.idx <= lower_idx {
            (active_tick.idx, upper_idx)
        } else if active_tick.idx >= lower_idx {
            (lower_idx, active_tick.idx)
        } else {
            (lower_idx, upper_idx)
        };

        let mut lower_ticks_just_outside_range = self
            .client
            .query(PoolLowerTickQuery::build(PoolLowerTickVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
                lower_idx: Some(lower_range_idx),
                liquidity_net_not: Some(SerdeI256(I256::ZERO)),
            }))
            .await?;

        let lower_tick_just_outside_range =
            if let Some(lower_tick) = lower_ticks_just_outside_range.ticks.pop() {
                lower_tick
            } else {
                return Ok(ActiveTickAndLiquidityInRange {
                    active_tick,
                    liquidity_in_range: LiquidityInRange {
                        from: lower_idx,
                        to: upper_idx,
                        liquidity: U256::ZERO,
                    },
                });
            };

        let mut ticks_in_range = self
            .fetch_pool_ticks_in_range(pool_id, lower_range_idx, upper_range_idx)
            .await?;

        ticks_in_range.sort_by_key(|t| t.idx);

        let ambient_liquidity: I256 = pool.ambient_liquidity.0.try_into()?;
        let mut liquidity_in_range =
            lower_tick_just_outside_range.liquidity_net.0 + ambient_liquidity;

        let mut ticks = vec![Tick {
            idx: lower_tick_just_outside_range.idx,
            liquidity_net: lower_tick_just_outside_range.liquidity_net.0,
        }];
        ticks.extend(ticks_in_range.into_iter());

        for tick in ticks.into_iter() {
            liquidity_in_range += tick.liquidity_net;
        }

        let liquidity_in_range: U256 = liquidity_in_range.try_into()?;

        Ok(ActiveTickAndLiquidityInRange {
            active_tick,
            liquidity_in_range: LiquidityInRange {
                from: lower_idx,
                to: upper_idx,
                liquidity: liquidity_in_range,
            },
        })
    }
}
