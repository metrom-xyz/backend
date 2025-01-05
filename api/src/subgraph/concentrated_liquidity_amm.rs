use alloy::{
    hex::ToHexExt,
    primitives::{Address, BigIntConversionError, U256},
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
struct SubgraphPoolTick {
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
    pool: Option<SubgraphPoolTick>,
}

// ticks in range query

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Tick")]
pub struct SubgraphTickInRange {
    pub idx: SerdeI256,
    pub liquidity_gross: SerdeU256,
    pub liquidity_net: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct PoolTicksInRangeVariables {
    pool: Option<String>,
    lower_idx: Option<SerdeI256>,
    upper_idx: Option<SerdeI256>,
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
        orderBy: idx,
        orderDirection: asc,
        where: { pool: $pool, idx_gte: $lower_idx, idx_lte: $upper_idx }
    )]
    ticks: Vec<SubgraphTickInRange>,
}

pub struct ActiveTick {
    pub idx: i32,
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

    #[tracing::instrument(skip_all)]
    pub async fn fetch_pool_ticks_in_range(
        &self,
        pool: Address,
        lower_idx: i32,
        upper_idx: i32,
    ) -> Result<Vec<SubgraphTickInRange>, FetchPoolTicksInRangeError> {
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
            }))
            .await
            .map(|response| response.ticks)
            .map_err(FetchPoolTicksInRangeError::Query)?;

        Ok(ticks)
    }
}
