use std::num::NonZeroU32;

use anyhow::Context;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::{reqwest::post_graphql, GraphQLQuery};

use crate::commons::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

type BigInt = String;

#[derive(GraphQLQuery)]
#[graphql(
    schema_path = "graphql-schemas/blocks-subgraph/schema.json",
    query_path = "graphql-schemas/blocks-subgraph/latest-block-with-offset.gql"
)]
struct LatestBlockWithOffset;

pub struct BlockNumberWithTimestamp {
    pub number: u64,
    pub timestamp: u64,
}

pub struct BlocksSubgraphClient {
    inner: reqwest::Client,
    url: reqwest::Url,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl BlocksSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(url: U) -> anyhow::Result<Self> {
        Ok(BlocksSubgraphClient {
            inner: reqwest::Client::builder()
                .timeout(SUBGRAPH_TIMEOUT)
                .build()
                .context("Could not build inner reqwest client for blocks subgraph")?,
            url: url.into_url()?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(SUBGRAPH_MAX_RPS).unwrap(),
            )),
        })
    }

    pub async fn fetch_latest_block_number_with_timestamp(
        &self,
        reorg_offset: u8,
    ) -> anyhow::Result<BlockNumberWithTimestamp> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<LatestBlockWithOffset, _>(
            &self.inner,
            self.url.clone(),
            latest_block_with_offset::Variables {
                reorg_offset: reorg_offset as i64,
            },
        )
        .await?;

        let blocks = response
            .data
            .map(|data| data.blocks)
            .ok_or(anyhow::anyhow!(format!(
                "Could not extract latest blocks from response"
            )))?;

        if blocks.len() != reorg_offset as usize {
            Err(anyhow::anyhow!(
                "Expected {} blocks to be returned from query, but {} received",
                reorg_offset,
                blocks.len()
            ))?;
        }

        let (block_number_string, block_timestamp_string) = blocks
            .last()
            .map(|block| (block.number.clone(), block.timestamp.clone()))
            .ok_or(anyhow::anyhow!(format!(
                "Could not extract latest block with reorg offset from response"
            )))?;

        let block_number = block_number_string.parse::<u64>().context(format!(
            "Could not parse block number {block_number_string} to u64"
        ))?;

        let block_timestamp = block_timestamp_string.parse::<u64>().context(format!(
            "Could not parse block timestamp {block_timestamp_string} to u64"
        ))?;

        Ok(BlockNumberWithTimestamp {
            number: block_number,
            timestamp: block_timestamp,
        })
    }
}
