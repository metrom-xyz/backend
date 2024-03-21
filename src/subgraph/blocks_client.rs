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

    pub async fn fetch_latest_block_number(&self, offset: u8) -> anyhow::Result<u64> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<LatestBlockWithOffset, _>(
            &self.inner,
            self.url.clone(),
            latest_block_with_offset::Variables {
                reorg_offset: offset as i64,
            },
        )
        .await
        .context(format!(
            "Could not fetch latest block number with offset {}",
            offset
        ))?;

        if let Some(errors) = response.errors {
            Err(anyhow::anyhow!(format!(
                "Error while fetching latest block number with offset {}: {:?}",
                offset, errors
            )))?;
        }

        let raw_blocks = response
            .data
            .context(format!(
                "No data while fetching latest block number with offset {}",
                offset
            ))?
            .blocks;

        if raw_blocks.len() == 0 || raw_blocks.len() != offset as usize {
            Err(anyhow::anyhow!(
                "Expected {} blocks to be returned from query, but {} were received",
                offset,
                raw_blocks.len()
            ))?;
        }

        let number = raw_blocks.last().unwrap().number.clone();

        number
            .parse::<u64>()
            .context(format!("Could not parse {} to u64", number))
    }
}
