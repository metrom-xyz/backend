use alloy::{
    hex::ToHexExt,
    primitives::{Address, I256},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{concentrated_liquidity_amm_subgraph_schema as schema, SerdeI256, SerdeU256},
};
use thiserror::Error;

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// current tick query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
struct PoolTick {
    tick: SerdeI256,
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
    pool: Option<PoolTick>,
}

// ticks in range query

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Tick")]
pub struct TickInRange {
    pub idx: SerdeI256,
    pub liquidity_gross: SerdeU256,
    pub liquidity_net: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct PoolTicksInRangeVariables {
    pool: Option<String>,
    half_range: i32,
    current_tick: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTicksInRangeVariables"
)]
struct PoolTicksInRangeQuery {
    #[arguments(
        first: $half_range,
        orderBy: idx,
        orderDirection: desc,
        where: { pool: $pool, idx_lte: $current_tick }
    )]
    #[cynic(rename = "ticks")]
    lower_range: Vec<TickInRange>,
    #[arguments(
        first: $half_range,
        orderBy: idx,
        orderDirection: asc,
        where: { pool: $pool, idx_gt: $current_tick }
    )]
    #[cynic(rename = "ticks")]
    upper_range: Vec<TickInRange>,
}

#[derive(Error, Debug)]
pub enum FetchPoolTicksError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

pub struct ConcentratedLiquidityAmmSubgraphClient {
    client: SubgraphClient,
}

impl ConcentratedLiquidityAmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_pool_tick(&self, pool: Address) -> Result<Option<I256>, SubgraphQueryError> {
        Ok(self
            .client
            .query(PoolTickQuery::build(PoolTickVariables {
                pool: pool.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool
            .map(|pool| pool.tick.0))
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_pool_ticks_in_range(
        &self,
        pool: Address,
        current_tick: I256,
        surrounding_ticks_amount: i32,
    ) -> Result<Vec<TickInRange>, FetchPoolTicksError> {
        let mut ticks = self
            .client
            .query(PoolTicksInRangeQuery::build(PoolTicksInRangeVariables {
                pool: pool.encode_hex_with_prefix().into(),
                current_tick: Some(current_tick.into()),
                half_range: surrounding_ticks_amount / 2,
            }))
            .await
            .map_err(FetchPoolTicksError::Query)?;

        // println!("{ticks:?}");

        ticks.lower_range.extend(ticks.upper_range);

        Ok(ticks.lower_range)
    }
}
