use std::sync::{Arc, LazyLock};

use alloy::{
    eips::{BlockId, BlockNumberOrTag},
    providers::Provider,
    rpc::types::BlockTransactionsKind,
    transports::{RpcError, TransportErrorKind},
};
use chrono::DateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::{
        subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
        RetryableReqwestProvider,
    },
    traits::ToPrimitive,
    types::{Address, BigDecimal, BigUint, BigUintFromI32Error, LightBlock},
};
use thiserror::Error;

use crate::commons::{SubgraphFetchedPool, SubgraphFetchedToken};

use super::{
    amm_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};

static BD_100: LazyLock<BigDecimal> = LazyLock::new(|| "100".parse::<BigDecimal>().unwrap());

// get currently indexed block query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "_Block_")]
pub struct IndexedBlock {
    pub number: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "_Meta_")]
pub struct Meta {
    pub block: IndexedBlock,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Query")]
struct IndexedBlockQuery {
    _meta: Option<Meta>,
}

// get pools at block query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Token")]
pub struct Token {
    #[cynic(rename = "id")]
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
pub struct Pool {
    #[cynic(rename = "id")]
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub token0_tvl: BigDecimal,
    pub token1_tvl: BigDecimal,
    pub token0_price: BigDecimal,
    pub token1_price: BigDecimal,
    pub fee: BigUint,
}

#[derive(QueryVariables, Debug)]
pub struct PoolsAtBlockVariables {
    page_size: i32,
    block: i32,
    last_id: Option<Address>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolsAtBlockVariables"
)]
struct PoolsAtBlockQuery {
    #[arguments(
        first: $page_size,
        block: { number: $block },
        where: { id_gt: $last_id }
    )]
    pools: Vec<Pool>,
}

#[derive(Error, Debug)]
pub enum FetchLatestIndexedBlockError {
    #[error("Cannot fetch subgraph indexing block")]
    Query(#[source] SubgraphQueryError),
    #[error("No indexed block object found")]
    NoMeta,
    #[error("Error while fetching block with number {0}")]
    FetchBlock(u64, #[source] RpcError<TransportErrorKind>),
    #[error("No block with number {0} returned")]
    NoBlock(u64),
    #[error("Could not convert indexed block timestamp {0} to NaiveDateTime")]
    ConvertTimestamp(u64),
    #[error("Could not convert indexed block number")]
    ConvertNumber(#[source] BigUintFromI32Error),
}

#[derive(Error, Debug)]
pub enum FetchPoolsError {
    #[error("Cannot convert given block value {0} to i32")]
    ConvertBlock(BigUint),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

pub struct AmmSubgraphClient {
    amm: String,
    fee_unit: BigDecimal,
    inner: SubgraphClient,
}

impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(
        amm: String,
        url: U,
        fee_unit: BigUint,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            amm,
            fee_unit: fee_unit.into(),
            inner: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_latest_indexed_block(
        &self,
        rpc_provider: Arc<RetryableReqwestProvider>,
    ) -> Result<LightBlock, FetchLatestIndexedBlockError> {
        let indexed_block_number = self
            .inner
            .query(IndexedBlockQuery::build(()))
            .await
            .map_err(FetchLatestIndexedBlockError::Query)?
            ._meta
            .ok_or(FetchLatestIndexedBlockError::NoMeta)?
            .block
            .number as u64;

        let block = rpc_provider
            .get_block(
                BlockId::Number(BlockNumberOrTag::Number(indexed_block_number)),
                BlockTransactionsKind::Hashes,
            )
            .await
            .map_err(|err| FetchLatestIndexedBlockError::FetchBlock(indexed_block_number, err))?
            .ok_or(FetchLatestIndexedBlockError::NoBlock(indexed_block_number))?;

        let timestamp = DateTime::from_timestamp(block.header.timestamp as i64, 0)
            .ok_or(FetchLatestIndexedBlockError::ConvertTimestamp(
                block.header.timestamp,
            ))?
            .naive_utc();

        Ok(LightBlock {
            number: indexed_block_number.into(),
            timestamp,
        })
    }

    pub async fn fetch_pools(
        &self,
        block_number: &BigUint,
        base_token_addresses: Vec<&Address>,
    ) -> Result<(String, Vec<SubgraphFetchedPool>), FetchPoolsError> {
        let mut last_id = Address::zero();

        let mut pools = vec![];
        loop {
            let block = block_number
                .clone()
                .to_i32()
                .ok_or(FetchPoolsError::ConvertBlock(block_number.clone()))?;
            let paged_pools = self
                .inner
                .query(PoolsAtBlockQuery::build(PoolsAtBlockVariables {
                    page_size: SUBGRAPH_PAGE_SIZE,
                    block,
                    last_id: Some(last_id),
                }))
                .await
                .map_err(FetchPoolsError::Query)?
                .pools;

            last_id = if paged_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::zero()
            } else {
                paged_pools.last().unwrap().address
            };

            pools.extend(
                paged_pools
                    .into_iter()
                    .filter(|pool| {
                        base_token_addresses.contains(&&pool.token0.address)
                            || base_token_addresses.contains(&&pool.token1.address)
                    })
                    .map(|pool| {
                        let pool_fee: BigDecimal = pool.fee.into();
                        let pool_fee = pool_fee / self.fee_unit.clone() * BD_100.clone();

                        SubgraphFetchedPool {
                            address: pool.address,
                            token0: SubgraphFetchedToken {
                                address: pool.token0.address,
                                symbol: pool.token0.symbol,
                                name: pool.token0.name,
                                decimals: pool.token0.decimals,
                                price: pool.token0_price,
                                tvl: pool.token0_tvl,
                            },
                            token1: SubgraphFetchedToken {
                                address: pool.token1.address,
                                symbol: pool.token1.symbol,
                                name: pool.token1.name,
                                decimals: pool.token1.decimals,
                                price: pool.token1_price,
                                tvl: pool.token1_tvl,
                            },
                            fee: pool_fee,
                        }
                    }),
            );

            if last_id.is_zero() {
                break;
            }
        }

        Ok((self.amm.clone(), pools))
    }
}
