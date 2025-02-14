use alloy::primitives::ruint::FromUintError;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{blocks_subgraph_schema as schema, SerdeU256},
    types::LightBlock,
    utils::{naive_date_time_to_u256, u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use thiserror::Error;
use tracing::Instrument;

use crate::constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// latest block with offset query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "blocks-subgraph", graphql_type = "Block")]
struct Block {
    number: SerdeU256,
    timestamp: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct LatestBlockWithOffsetVariables {
    skip: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "blocks-subgraph",
    graphql_type = "Query",
    variables = "LatestBlockWithOffsetVariables"
)]
struct LatestBlockWithOffsetQuery {
    #[arguments(orderBy: number, orderDirection: desc, first: 1, skip: $skip)]
    blocks: Vec<Block>,
}

// block at timestamp query structs

#[derive(QueryVariables, Debug)]
struct BlockAtTimestampVariables {
    timestamp: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "blocks-subgraph",
    graphql_type = "Query",
    variables = "BlockAtTimestampVariables"
)]
struct BlockAtTimestampQuery {
    #[arguments(first: 1, orderBy: timestamp, orderDirection: asc, where: { timestamp_gte: $timestamp })]
    blocks: Vec<Block>,
}

#[derive(Error, Debug)]
pub enum FetchLatestBlockError {
    #[error("Invalid offset {0} given")]
    InvalidOffset(i32),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Expected 1 block to be returned, but 0 were received")]
    InconsistentBlocksAmount,
    #[error("Error while converting block number to i64")]
    ConvertBlockNumber(FromUintError<i64>),
    #[error("Error while converting block timestamp to date")]
    ConvertTimestamp(NaiveDateTimeFromU256Error),
}

#[derive(Error, Debug)]
pub enum FetchBlockAtError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Expected 1 block to be returned, but 0 were received")]
    InconsistentBlocksAmount,
    #[error("Error while converting block number to i64")]
    ConvertBlockNumber(FromUintError<i64>),
    #[error("Error while converting block timestamp to date")]
    ConvertTimestamp(NaiveDateTimeFromU256Error),
}

pub struct BlocksSubgraphClient(SubgraphClient);

#[cfg_attr(test, mockall::automock)]
impl BlocksSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }

    pub async fn fetch_latest_block(
        &self,
        offset: i32,
    ) -> Result<LightBlock, FetchLatestBlockError> {
        let skip = if offset == 0 { offset } else { offset - 1 };
        let block = self
            .0
            .query(LatestBlockWithOffsetQuery::build(
                LatestBlockWithOffsetVariables { skip },
            ))
            .in_current_span()
            .await
            .map_err(FetchLatestBlockError::Query)?
            .blocks
            .pop()
            .ok_or(FetchLatestBlockError::InconsistentBlocksAmount)?;

        let number: i64 = block
            .number
            .0
            .try_into()
            .map_err(FetchLatestBlockError::ConvertBlockNumber)?;

        Ok(LightBlock {
            number,
            timestamp: u256_to_naive_date_time(block.timestamp.0)
                .map_err(FetchLatestBlockError::ConvertTimestamp)?,
        })
    }

    pub async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
    ) -> Result<LightBlock, FetchBlockAtError> {
        let block = self
            .0
            .query(BlockAtTimestampQuery::build(BlockAtTimestampVariables {
                timestamp: Some(SerdeU256(naive_date_time_to_u256(timestamp))),
            }))
            .in_current_span()
            .await
            .map_err(FetchBlockAtError::Query)?
            .blocks
            .pop()
            .ok_or(FetchBlockAtError::InconsistentBlocksAmount)?;

        let number: i64 = block
            .number
            .0
            .try_into()
            .map_err(FetchBlockAtError::ConvertBlockNumber)?;

        Ok(LightBlock {
            number,
            timestamp: u256_to_naive_date_time(block.timestamp.0)
                .map_err(FetchBlockAtError::ConvertTimestamp)?,
        })
    }
}

#[cfg(test)]
mod test {
    use alloy::primitives::U256;

    use super::*;

    #[test]
    fn test_latest_block_with_offset_query() {
        let operation =
            LatestBlockWithOffsetQuery::build(LatestBlockWithOffsetVariables { skip: 2 });
        assert_eq!(
            operation.query,
            "query LatestBlockWithOffsetQuery($skip: Int!) {\n  blocks(orderBy: number, orderDirection: desc, first: 1, skip: $skip) {\n    number\n    timestamp\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"skip\":2}"
        );
    }

    #[test]
    fn test_block_at_timestamp_query() {
        let operation = BlockAtTimestampQuery::build(BlockAtTimestampVariables {
            timestamp: Some(SerdeU256(U256::from(100))),
        });
        assert_eq!(
            operation.query,
            "query BlockAtTimestampQuery($timestamp: BigInt) {\n  blocks(first: 1, orderBy: timestamp, orderDirection: asc, where: {timestamp_gte: $timestamp}) {\n    number\n    timestamp\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"timestamp\":\"100\"}"
        );
    }
}
