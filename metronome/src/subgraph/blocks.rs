use std::num::NonZeroU32;

use async_trait::async_trait;
use chrono::NaiveDateTime;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use metrom_commons::{BigInt, BigUint};
use num_traits::cast::ToPrimitive;
use thiserror::Error;

use super::{
    queries::{
        block_at_timestamp, latest_block_with_offset, BlockAtTimestamp, LatestBlockWithOffset,
    },
    SubgraphClientError,
};
use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT},
    types::BlockNumberAndTime,
};

#[derive(Error, Debug)]
pub enum FetchLatestBlockError {
    #[error("Invalid offset {0} given")]
    InvalidOffset(BigUint),
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected {0} blocks to be returned, but {1} were received")]
    InconsistentBlocksAmount(BigUint, usize),
    #[error("Error while converting negative value {0} to block number")]
    NegativeNumber(BigInt),
    #[error("Error while parsing string {0} to block time")]
    ParseTime(String, #[source] chrono::ParseError),
}

#[derive(Error, Debug)]
pub enum FetchBlockAtError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected {0} block to be returned, but {1} were received")]
    InconsistentBlocksAmount(usize, usize),
    #[error("Error while parsing negative value {0} to block number")]
    NegativeNumber(BigInt),
    #[error("Error while parsing string {0} to block time")]
    ParseTime(String, #[source] chrono::ParseError),
}

#[derive(Error, Debug)]
#[cfg(feature = "cli")]
pub enum FetchBlockTimestampError {
    #[error("Could not convert number to i64")]
    Number,
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Expected 1 block to be returned, but {0} were received")]
    MoreThanOneBlock(usize),
    #[error("Error while parsing string {0} to block time")]
    ParseTime(String, #[source] chrono::ParseError),
}

#[async_trait]
pub trait AsyncBlocksSubgraphOps {
    async fn fetch_latest_block(
        &self,
        offset: &BigUint,
    ) -> Result<BlockNumberAndTime, FetchLatestBlockError>;

    async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
        offset: Option<usize>,
    ) -> Result<BlockNumberAndTime, FetchBlockAtError>;

    #[cfg(feature = "cli")]
    async fn fetch_block_timestamp(
        &self,
        number: &BigUint,
    ) -> Result<NaiveDateTime, FetchBlockTimestampError>;
}

pub trait BlocksSubgraphOps: AsyncBlocksSubgraphOps + Send + Sync + 'static {}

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
}

impl BlocksSubgraphOps for BlocksSubgraphClient {}

#[async_trait]
impl AsyncBlocksSubgraphOps for BlocksSubgraphClient {
    async fn fetch_latest_block(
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

        let number = raw_block
            .number
            .to_biguint()
            .ok_or(FetchLatestBlockError::NegativeNumber(
                raw_block.number.clone(),
            ))?;

        let raw_timestamp = raw_block.timestamp.to_string();
        let time = NaiveDateTime::parse_from_str(&raw_timestamp, "%s")
            .map_err(|err| FetchLatestBlockError::ParseTime(raw_timestamp, err))?;

        Ok(BlockNumberAndTime { number, time })
    }

    async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
        offset: Option<usize>,
    ) -> Result<BlockNumberAndTime, FetchBlockAtError> {
        self.rate_limiter.until_ready().await;

        let timestamp: i64 = timestamp.and_utc().timestamp();
        let amount = if let Some(offset) = offset {
            offset + 1
        } else {
            1
        } as i64;

        let response = post_graphql::<BlockAtTimestamp, _>(
            &self.inner,
            self.url.clone(),
            block_at_timestamp::Variables { timestamp, amount },
        )
        .await
        .map_err(|err| FetchBlockAtError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchBlockAtError::Errors(errors))?;
        }

        let raw_blocks = response.data.ok_or(FetchBlockAtError::NoData)?.blocks;

        let raw_blocks_len = raw_blocks.len();
        if raw_blocks_len != amount as usize {
            Err(FetchBlockAtError::InconsistentBlocksAmount(
                amount as usize,
                raw_blocks_len,
            ))?;
        }

        let raw_block = raw_blocks.last().unwrap();

        let number = raw_block
            .number
            .to_biguint()
            .ok_or(FetchBlockAtError::NegativeNumber(raw_block.number.clone()))?;

        let raw_timestamp = raw_block.timestamp.to_string();
        let time = NaiveDateTime::parse_from_str(raw_timestamp.as_ref(), "%s")
            .map_err(|err| FetchBlockAtError::ParseTime(raw_timestamp, err))?;

        Ok(BlockNumberAndTime { number, time })
    }

    #[cfg(feature = "cli")]
    async fn fetch_block_timestamp(
        &self,
        number: &BigUint,
    ) -> Result<NaiveDateTime, FetchBlockTimestampError> {
        use super::queries::{block_timestamp, BlockTimestamp};

        self.rate_limiter.until_ready().await;

        let number = number.to_i64().ok_or(FetchBlockTimestampError::Number)?;

        let response = post_graphql::<BlockTimestamp, _>(
            &self.inner,
            self.url.clone(),
            block_timestamp::Variables { number },
        )
        .await
        .map_err(FetchBlockTimestampError::Network)?;

        if let Some(errors) = response.errors {
            Err(FetchBlockTimestampError::Errors(errors))?;
        }

        let raw_blocks = response
            .data
            .ok_or(FetchBlockTimestampError::NoData)?
            .blocks;

        let raw_blocks_len = raw_blocks.len();
        if raw_blocks_len != 1 {
            Err(FetchBlockTimestampError::MoreThanOneBlock(raw_blocks_len))?;
        }

        let raw_block = raw_blocks.first().unwrap();
        let raw_timestamp = raw_block.timestamp.to_string();
        NaiveDateTime::parse_from_str(raw_timestamp.as_ref(), "%s")
            .map_err(|err| FetchBlockTimestampError::ParseTime(raw_timestamp, err))
    }
}

#[cfg(test)]
mockall::mock! {
    pub BlocksSubgraphClient {}

    impl BlocksSubgraphOps for BlocksSubgraphClient {}

    #[async_trait]
    impl AsyncBlocksSubgraphOps for BlocksSubgraphClient {
        async fn fetch_latest_block(
            &self,
            offset: &BigUint,
        ) -> Result<BlockNumberAndTime, FetchLatestBlockError>;

        async fn fetch_block_at(
            &self,
            timestamp: NaiveDateTime,
            offset: Option<usize>
        ) -> Result<BlockNumberAndTime, FetchBlockAtError>;

        #[cfg(feature = "cli")]
        async fn fetch_block_timestamp(
            &self,
            number: &BigUint,
        ) -> Result<NaiveDateTime, FetchBlockTimestampError>;
    }
}
