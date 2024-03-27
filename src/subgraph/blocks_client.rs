use std::{
    num::{NonZeroU32, ParseIntError, TryFromIntError},
    time::{Duration, SystemTime, SystemTimeError, UNIX_EPOCH},
};

use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use num_bigint::ParseBigIntError;
use num_traits::cast::ToPrimitive;
use thiserror::Error;

use super::{
    queries::{
        block_at_timestamp, latest_block_with_offset, BlockAtTimestamp, LatestBlockWithOffset,
    },
    SubgraphClientError,
};
use crate::{
    commons::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT},
    db::BigUint,
};

#[derive(Error, Debug)]
pub enum FetchLatestBlockError {
    #[error("Invalid offset {0} given")]
    InvalidOffset(BigUint),
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected {0} blocks to be returned, but {1} were received")]
    InconsistentBlocksAmount(BigUint, usize),
    #[error("Error while parsing string {0} to block number")]
    ParseNumber(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to block time")]
    ParseTime(String, #[source] ParseIntError),
}

#[derive(Error, Debug)]
pub enum FetchBlockAtError {
    #[error("Given block timestamp is from before the UNIX epoch")]
    PastTimestamp(#[source] SystemTimeError),
    #[error("Given block timestamp does not fit into an i64")]
    InvalidTimestamp(#[source] TryFromIntError),
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected 1 block to be returned, but {0} were received")]
    MoreThanOneBlock(usize),
    #[error("Error while parsing string {0} to block number")]
    ParseNumber(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to block time")]
    ParseTime(String, #[source] ParseIntError),
}

pub struct BlockNumberAndTime {
    pub number: BigUint,
    pub time: SystemTime,
}

pub struct BlocksSubgraphClient {
    inner: reqwest::Client,
    url: reqwest::Url,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl BlocksSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(BlocksSubgraphClient {
            inner: reqwest::Client::builder()
                .timeout(SUBGRAPH_TIMEOUT)
                .build()
                .map_err(|err| SubgraphClientError::InnerClient(err))?,
            url: url
                .into_url()
                .map_err(|err| SubgraphClientError::Url(err))?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(SUBGRAPH_MAX_RPS).unwrap(),
            )),
        })
    }

    pub async fn fetch_latest_block(
        &self,
        offset: &BigUint,
    ) -> Result<BlockNumberAndTime, FetchLatestBlockError> {
        self.rate_limiter.until_ready().await;

        let reorg_offset = offset
            .to_i64()
            .ok_or(FetchLatestBlockError::InvalidOffset(offset.clone()))?;
        let response = post_graphql::<LatestBlockWithOffset, _>(
            &self.inner,
            self.url.clone(),
            latest_block_with_offset::Variables { reorg_offset },
        )
        .await
        .map_err(|err| FetchLatestBlockError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchLatestBlockError::Errors(errors))?;
        }

        let raw_blocks = response.data.ok_or(FetchLatestBlockError::NoData)?.blocks;

        let raw_blocks_len = raw_blocks.len();
        if raw_blocks_len == 0
            || raw_blocks_len
                != offset
                    .to_usize()
                    .ok_or(FetchLatestBlockError::InvalidOffset(offset.clone()))?
        {
            Err(FetchLatestBlockError::InconsistentBlocksAmount(
                offset.clone(),
                raw_blocks_len,
            ))?;
        }

        let raw_block = raw_blocks.last().unwrap();

        let number = (&raw_block.number)
            .parse::<BigUint>()
            .map_err(|err| FetchLatestBlockError::ParseNumber(raw_block.number.clone(), err))?;

        let time = raw_block
            .timestamp
            .parse::<u64>()
            .map_err(|err| FetchLatestBlockError::ParseTime(raw_block.timestamp.clone(), err))?;
        let time = UNIX_EPOCH + Duration::from_secs(time);

        Ok(BlockNumberAndTime { number, time })
    }

    pub async fn fetch_block_at(
        &self,
        timestamp: SystemTime,
    ) -> Result<BlockNumberAndTime, FetchBlockAtError> {
        self.rate_limiter.until_ready().await;

        let timestamp: i64 = timestamp
            .duration_since(UNIX_EPOCH)
            .map_err(|err| FetchBlockAtError::PastTimestamp(err))?
            .as_secs()
            .try_into()
            .map_err(|err| FetchBlockAtError::InvalidTimestamp(err))?;

        let response = post_graphql::<BlockAtTimestamp, _>(
            &self.inner,
            self.url.clone(),
            block_at_timestamp::Variables { timestamp },
        )
        .await
        .map_err(|err| FetchBlockAtError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchBlockAtError::Errors(errors))?;
        }

        let raw_blocks = response.data.ok_or(FetchBlockAtError::NoData)?.blocks;

        let raw_blocks_len = raw_blocks.len();
        if raw_blocks_len != 1 {
            Err(FetchBlockAtError::MoreThanOneBlock(raw_blocks_len))?;
        }

        let raw_block = raw_blocks.first().unwrap();

        let number = raw_block
            .number
            .parse::<BigUint>()
            .map_err(|err| FetchBlockAtError::ParseNumber(raw_block.number.clone(), err))?;

        let time = raw_block
            .timestamp
            .parse::<u64>()
            .map_err(|err| FetchBlockAtError::ParseTime(raw_block.timestamp.clone(), err))?;
        let time = UNIX_EPOCH + Duration::from_secs(time);

        Ok(BlockNumberAndTime { number, time })
    }
}
