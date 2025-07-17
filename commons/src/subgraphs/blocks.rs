use std::time::Duration;

use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{SerdeU256, blocks_subgraph_schema as schema},
    types::LightBlock,
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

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
pub struct BlocksSubgraphClient {
    client: SubgraphClient,
    safe_block_offset: i32,
}

#[mockall::automock]
impl BlocksSubgraphClient {
    pub fn new(
        url: String,
        timeout: Duration,
        max_rps: u32,
        safe_block_offset: u64,
    ) -> anyhow::Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url, timeout, max_rps)?,
            safe_block_offset: if safe_block_offset == 0 {
                safe_block_offset
            } else {
                safe_block_offset - 1
            } as i32,
        })
    }

    pub async fn fetch_latest_safe_block(&self) -> anyhow::Result<LightBlock> {
        let block = self
            .client
            .query(LatestBlockWithOffsetQuery::build(
                LatestBlockWithOffsetVariables {
                    skip: self.safe_block_offset,
                },
            ))
            .in_current_span()
            .await?
            .blocks
            .pop()
            .context("No blocks fetched")?;

        let number: i64 = block.number.0.try_into()?;

        Ok(LightBlock {
            number,
            timestamp: u256_to_naive_date_time(block.timestamp.0)?,
        })
    }

    pub async fn fetch_block_at(&self, timestamp: NaiveDateTime) -> anyhow::Result<LightBlock> {
        let block = self
            .client
            .query(BlockAtTimestampQuery::build(BlockAtTimestampVariables {
                timestamp: Some(SerdeU256(naive_date_time_to_u256(timestamp))),
            }))
            .in_current_span()
            .await?
            .blocks
            .pop()
            .context("No blocks fetched")?;

        let number: i64 = block.number.0.try_into()?;

        Ok(LightBlock {
            number,
            timestamp: u256_to_naive_date_time(block.timestamp.0)?,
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
