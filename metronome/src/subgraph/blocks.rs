use async_trait::async_trait;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    traits::{ToPrimitive, Zero},
    types::{BigUint, NaiveDateTimeFromBigUintError},
};
#[cfg(test)]
use mockall::automock;
use thiserror::Error;

use super::{blocks_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};
use crate::types::LightBlock;

// latest block with offset query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "blocks-subgraph", graphql_type = "Block")]
struct Block {
    number: BigUint,
    timestamp: BigUint,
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
    timestamp: Option<BigUint>,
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
    InvalidOffset(BigUint),
    #[error("Cannot convert given skip value {0} to i32")]
    ConvertSkip(BigUint),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Expected 1 block to be returned, but 0 were received")]
    InconsistentBlocksAmount,
    #[error("Error while converting block timestamp to date")]
    ConvertTimestamp(NaiveDateTimeFromBigUintError),
}

#[derive(Error, Debug)]
pub enum FetchBlockAtError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Expected 1 block to be returned, but 0 were received")]
    InconsistentBlocksAmount,
    #[error("Error while converting block timestamp to date")]
    ConvertTimestamp(NaiveDateTimeFromBigUintError),
}

#[async_trait]
#[cfg_attr(test, automock)]
pub trait BlocksSubgraph: Send + Sync + 'static {
    async fn fetch_latest_block(
        &self,
        offset: &BigUint,
    ) -> Result<LightBlock, FetchLatestBlockError>;

    async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
    ) -> Result<LightBlock, FetchBlockAtError>;
}

pub struct BlocksSubgraphClient(SubgraphClient);

impl BlocksSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }
}

#[async_trait]
impl BlocksSubgraph for BlocksSubgraphClient {
    async fn fetch_latest_block(
        &self,
        offset: &BigUint,
    ) -> Result<LightBlock, FetchLatestBlockError> {
        let skip = if offset.is_zero() {
            offset.clone()
        } else {
            offset.clone() - BigUint::one()
        };
        let block = self
            .0
            .query(LatestBlockWithOffsetQuery::build(
                LatestBlockWithOffsetVariables {
                    skip: skip
                        .clone()
                        .to_i32()
                        .ok_or(FetchLatestBlockError::ConvertSkip(skip))?,
                },
            ))
            .await
            .map_err(FetchLatestBlockError::Query)?
            .blocks
            .pop()
            .ok_or(FetchLatestBlockError::InconsistentBlocksAmount)?;

        Ok(LightBlock {
            number: block.number,
            timestamp: block
                .timestamp
                .try_into()
                .map_err(FetchLatestBlockError::ConvertTimestamp)?,
        })
    }

    async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
    ) -> Result<LightBlock, FetchBlockAtError> {
        let block = self
            .0
            .query(BlockAtTimestampQuery::build(BlockAtTimestampVariables {
                timestamp: Some(timestamp.and_utc().timestamp().into()),
            }))
            .await
            .map_err(FetchBlockAtError::Query)?
            .blocks
            .pop()
            .ok_or(FetchBlockAtError::InconsistentBlocksAmount)?;

        Ok(LightBlock {
            number: block.number,
            timestamp: block
                .timestamp
                .try_into()
                .map_err(FetchBlockAtError::ConvertTimestamp)?,
        })
    }
}

// #[cfg(test)]
// mod test {
//     use super::*;

//     #[test]
//     fn test_latest_block_with_offset_query() {
//         let operation =
//             LatestBlockWithOffsetQuery::build(LatestBlockWithOffsetVariables { skip: 2 });
//         assert_eq!(
//             operation.query,
//             "query LatestBlockWithOffsetQuery($skip: Int!) {\n  blocks(orderBy: number, orderDirection: desc, first: 1, skip: $skip) {\n    number\n    timestamp\n  }\n}\n\n"
//         );
//         assert_eq!(
//             serde_json::to_string(&operation.variables).unwrap(),
//             "{\"skip\":2}"
//         );
//     }

//     #[test]
//     fn test_block_at_timestamp_query() {
//         let operation = BlockAtTimestampQuery::build(BlockAtTimestampVariables {
//             timestamp: Some("100".parse::<BigUint>().unwrap()),
//         });
//         assert_eq!(
//             operation.query,
//             "query BlockAtTimestampQuery($timestamp: BigInt) {\n  blocks(first: 1, orderBy: timestamp, orderDirection: asc, where: {timestamp_gte: $timestamp, }) {\n    number\n    timestamp\n  }\n}\n\n"
//         );
//         assert_eq!(
//             serde_json::to_string(&operation.variables).unwrap(),
//             "{\"timestamp\":\"100\"}"
//         );
//     }
// }
