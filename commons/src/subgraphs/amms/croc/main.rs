use std::time::Duration;

use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        amms::{
            ActiveTick, ActiveTickAndLiquidityInRange, AmmSubgraphClient,
            ConcentratedAmmSubgraphClient, LiquidityInRange, Tick,
        },
        croc_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
        SortableUpdate,
    },
    types::{amm_pool_id::AmmPoolId, updates::Update},
    utils::{naive_date_time_to_u256, u256_to_naive_date_time, MAX_TICK, MIN_TICK},
};

use super::super::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolUpdateEvent};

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

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Position")]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: Option<i32>,
    upper_tick: Option<i32>,
    concentrated_liquidity: SerdeU256,
    ambient_liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct InitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialCampaignPositionsVariables"
)]
struct InitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: Option<i32>,
    upper_tick: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    concentrated_delta: SerdeI256,
    ambient_delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "TickChange")]
struct TickChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    new_tick: i32,
}

#[derive(QueryVariables, Debug)]
struct PoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_tick_change_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolEventsInRangeVariables"
)]
struct PoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            position_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tick_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    tick_changes: Vec<TickChange>,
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

pub struct CrocSubgraphClient {
    dex: String,
    client: SubgraphClient,
    page_size: usize,
}

impl CrocSubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }
}

impl AmmSubgraphClient for CrocSubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }
}

#[async_trait::async_trait]
impl ConcentratedAmmSubgraphClient for CrocSubgraphClient {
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

    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<ConcentratedAmmPoolLiquidityPosition>> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .client
                .query(InitialCampaignPositionsQuery::build(
                    InitialCampaignPositionsVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                    },
                ))
                .in_current_span()
                .await?
                .positions;

            last_id = if initial_positions.len() < self.page_size {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                let liquidity = initial_position.concentrated_liquidity.0
                    + initial_position.ambient_liquidity.0;
                if liquidity.is_zero() {
                    continue;
                }

                positions.push(ConcentratedAmmPoolLiquidityPosition {
                    id: initial_position.id.0,
                    owner: initial_position.owner.0,
                    liquidity,
                    direct: true,
                    lower_tick: initial_position.lower_tick.unwrap_or(MIN_TICK),
                    upper_tick: initial_position.upper_tick.unwrap_or(MAX_TICK),
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = self.page_size / 2;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_change_id = Bytes::new();
        let mut last_tick_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: self.page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_tick_change_id: Some(last_tick_change_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.tick_changes.last() {
                last_tick_change_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.tick_changes.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(SortableUpdate {
                    id: liquidity_change.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.position.id.0,
                            owner: liquidity_change.position.owner.0,
                            lower_tick: liquidity_change.position.lower_tick.unwrap_or(MIN_TICK),
                            upper_tick: liquidity_change.position.upper_tick.unwrap_or(MAX_TICK),
                            direct: true,
                            delta: liquidity_change.concentrated_delta.0
                                + liquidity_change.ambient_delta.0,
                        },
                    },
                });
            }

            for tick_moving_swap in response.tick_changes.into_iter() {
                updates.push(SortableUpdate {
                    id: tick_moving_swap.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(tick_moving_swap.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::TickChange(
                            tick_moving_swap.new_tick,
                        ),
                    },
                });
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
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

        if let None = pool {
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
