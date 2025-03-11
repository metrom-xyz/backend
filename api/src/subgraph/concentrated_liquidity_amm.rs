use std::cmp::Ordering;

use alloy::{
    hex::ToHexExt,
    primitives::{Address, BigIntConversionError, I256, U256},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{concentrated_liquidity_amm_subgraph_schema as schema, SerdeI256, SerdeU256},
};
use thiserror::Error;

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Tick")]
pub struct SubgraphTick {
    pub idx: SerdeI256,
    pub liquidity_net: SerdeI256,
}

// current tick query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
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
    schema = "concentrated-liquidity-amm-subgraph",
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
    lower_idx: Option<SerdeI256>,
    liquidity_net_not: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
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
    lower_idx: Option<SerdeI256>,
    upper_idx: Option<SerdeI256>,
    liquidity_net_not: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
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

pub struct ActiveTick {
    pub idx: i32,
    pub liquidity: U256,
}

pub struct LiquidityInRange {
    pub from: i32,
    pub to: i32,
    pub liquidity: U256,
}

#[derive(Error, Debug)]
pub enum FetchPoolTickError {
    #[error("Could not fetch pool tick")]
    Query(#[source] SubgraphQueryError),
    #[error("Could not convert tick to i32")]
    Convert(#[source] BigIntConversionError),
    #[error("No tick was returned for the pool")]
    InvalidPool,
}

#[derive(Error, Debug)]
pub enum FetchPoolTicksInRangeError {
    #[error("Could not convert tick range bound to i256")]
    ConvertTickRangeBound(#[source] BigIntConversionError),
    #[error("Could not fetch pool tick")]
    Query(#[source] SubgraphQueryError),
}

#[derive(Error, Debug)]
pub enum FetchActiveTickAndLiquidityInRangeError {
    #[error("Could not fetch active tick for pool {0}")]
    ActiveTick(Address, #[source] FetchPoolTickError),
    #[error("Could not fetch ticks just outside range {0} to {1} for pool {2}")]
    TicksJustOutsideRange(i32, i32, Address, #[source] SubgraphQueryError),
    #[error("Could not fetch ticks in range {0} to {1} for pool {2}")]
    TicksInRange(i32, i32, Address, #[source] FetchPoolTicksInRangeError),
    #[error("Could not convert tick idx")]
    ConvertTickIdx(#[source] BigIntConversionError),
    #[error("Negative liquidity")]
    NegativeLiquidity(#[source] BigIntConversionError),
}

pub struct ConcentratedLiquidityAmmSubgraphClient {
    chain_id: i32,
    dex: String,
    client: SubgraphClient,
}

impl ConcentratedLiquidityAmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(
        chain_id: i32,
        dex: String,
        url: U,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            dex,
            client: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_pool_active_tick(
        &self,
        pool: Address,
    ) -> Result<ActiveTick, FetchPoolTickError> {
        let pool = self
            .client
            .query(PoolTickQuery::build(PoolTickVariables {
                pool: pool.encode_hex_with_prefix().into(),
            }))
            .await
            .map_err(FetchPoolTickError::Query)?
            .pool;

        if let Some(pool) = pool {
            Ok(ActiveTick {
                idx: pool
                    .tick
                    .0
                    .try_into()
                    .map_err(FetchPoolTickError::Convert)?,
                liquidity: pool.liquidity.0,
            })
        } else {
            Err(FetchPoolTickError::InvalidPool)
        }
    }

    pub async fn fetch_pool_ticks_in_range(
        &self,
        pool: Address,
        lower_idx: i32,
        upper_idx: i32,
    ) -> Result<Vec<SubgraphTick>, FetchPoolTicksInRangeError> {
        let ticks = self
            .client
            .query(PoolTicksInRangeQuery::build(PoolTicksInRangeVariables {
                pool: pool.encode_hex_with_prefix().into(),
                lower_idx: Some(SerdeI256(
                    lower_idx
                        .try_into()
                        .map_err(FetchPoolTicksInRangeError::ConvertTickRangeBound)?,
                )),
                upper_idx: Some(SerdeI256(
                    upper_idx
                        .try_into()
                        .map_err(FetchPoolTicksInRangeError::ConvertTickRangeBound)?,
                )),
                liquidity_net_not: Some(SerdeI256(I256::ZERO)),
            }))
            .await
            .map(|response| response.ticks)
            .map_err(FetchPoolTicksInRangeError::Query)?;

        Ok(ticks)
    }

    pub async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool: Address,
        lower_idx: i32,
        upper_idx: i32,
    ) -> Result<
        (i32, String, Address, (ActiveTick, LiquidityInRange)),
        FetchActiveTickAndLiquidityInRangeError,
    > {
        let active_tick = self
            .fetch_pool_active_tick(pool)
            .await
            .map_err(|err| FetchActiveTickAndLiquidityInRangeError::ActiveTick(pool, err))?;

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
                pool: pool.encode_hex_with_prefix().into(),
                lower_idx: Some(SerdeI256(
                    lower_range_idx
                        .try_into()
                        .map_err(FetchActiveTickAndLiquidityInRangeError::ConvertTickIdx)?,
                )),
                liquidity_net_not: Some(SerdeI256(I256::ZERO)),
            }))
            .await
            .map_err(|err| {
                FetchActiveTickAndLiquidityInRangeError::TicksJustOutsideRange(
                    lower_range_idx,
                    upper_range_idx,
                    pool,
                    err,
                )
            })?;

        let lower_tick_just_outside_range =
            if let Some(lower_tick) = lower_ticks_just_outside_range.ticks.pop() {
                lower_tick
            } else {
                return Ok((
                    self.chain_id,
                    self.dex.clone(),
                    pool,
                    (
                        active_tick,
                        LiquidityInRange {
                            from: lower_idx,
                            to: upper_idx,
                            liquidity: U256::ZERO,
                        },
                    ),
                ));
            };

        let mut ticks_in_range = self
            .fetch_pool_ticks_in_range(pool, lower_range_idx, upper_range_idx)
            .await
            .map_err(|err| {
                FetchActiveTickAndLiquidityInRangeError::TicksInRange(
                    lower_range_idx,
                    upper_range_idx,
                    pool,
                    err,
                )
            })?;

        ticks_in_range.sort_by_key(|t| t.idx.0);

        let mut liquidity_in_range = lower_tick_just_outside_range.liquidity_net.0;

        let mut ticks = vec![lower_tick_just_outside_range];
        ticks.extend(ticks_in_range.into_iter());

        for tick in ticks.into_iter() {
            liquidity_in_range += tick.liquidity_net.0
        }

        let liquidity_in_range: U256 = liquidity_in_range
            .try_into()
            .map_err(FetchActiveTickAndLiquidityInRangeError::NegativeLiquidity)?;

        Ok((
            self.chain_id,
            self.dex.clone(),
            pool,
            (
                active_tick,
                LiquidityInRange {
                    from: lower_idx,
                    to: upper_idx,
                    liquidity: liquidity_in_range,
                },
            ),
        ))
    }
}
