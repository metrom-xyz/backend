use std::{num::NonZeroU32, sync::Arc};

use alloy::{
    eips::BlockId,
    providers::Provider,
    rpc::{
        client::{BatchRequest, RpcClientInner},
        types::{eth::Block, BlockTransactionsKind},
    },
    transports::{RpcError, TransportErrorKind},
};
use chrono::{DateTime, NaiveDateTime};
use futures::{stream::FuturesUnordered, StreamExt};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use thiserror::Error;

use crate::types::LightBlock;

use super::MetromProvider;

const BLOCKS_RANGE: u64 = 15;

#[derive(Error, Debug)]
pub enum NewError {
    #[error("Could not fetch latest safe block from RPC to compute block production rate")]
    FetchLatestSafe(#[source] RpcError<TransportErrorKind>),
    #[error("No latest safe block from RPC to compute block production rate")]
    NoLatestSafe,
    #[error(transparent)]
    FetchRange(#[from] FetchBlocksInRangeError),
    #[error("Could not fetch block by number from RPC to compute block production rate")]
    FetchByNumber(#[source] RpcError<TransportErrorKind>),
}

#[derive(Error, Debug)]
pub enum FetchLatestSafeBlockError {
    #[error("Could not fetch latest safe block from RPC")]
    Fetch(#[source] RpcError<TransportErrorKind>),
    #[error("Could not convert block timestamp {0} to DateTime")]
    ConvertTimestamp(u64),
    #[error("No latest safe block was returned by the RPC")]
    None,
}

#[derive(Error, Debug)]
pub enum FetchBlockAtError {
    #[error(transparent)]
    FetchLatestSafeBlock(#[from] FetchLatestSafeBlockError),
    #[error(
        "The given timestamp ({0}) is in the future compared to the latest safe block's ({1})"
    )]
    InTheFuture(NaiveDateTime, NaiveDateTime),
    #[error(transparent)]
    FetchRange(#[from] FetchBlocksInRangeError),
    #[error("Couldn't find block at timestamp {0}")]
    NoBlock(NaiveDateTime),
    #[error("Could not convert block timestamp {0} to DateTime")]
    ConvertTimestamp(u64),
}

pub struct RpcBlocksClient {
    block_production_interval_seconds: u64,
    rate_limiter: DefaultDirectRateLimiter,
    client: Arc<MetromProvider>,
}

#[mockall::automock]
impl RpcBlocksClient {
    pub async fn new(rpc_provider: Arc<MetromProvider>, max_rps: u32) -> Result<Self, NewError> {
        let rate_limiter =
            RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap()));

        rate_limiter.until_ready().await;

        let latest_block = rpc_provider
            .get_block(BlockId::safe(), BlockTransactionsKind::Hashes)
            .await
            .map_err(NewError::FetchLatestSafe)?
            .ok_or(NewError::NoLatestSafe)?;

        rate_limiter.until_ready().await;
        let blocks = fetch_blocks_in_range(
            rpc_provider.client(),
            latest_block.header.number - BLOCKS_RANGE,
            latest_block.header.number,
        )
        .await?;

        let mut block_intervals_sum = 0.0;
        let mut last_timestamp = 0;
        for block in blocks.into_iter() {
            if last_timestamp != 0 {
                block_intervals_sum += (block.header.timestamp - last_timestamp) as f64;
            }
            last_timestamp = block.header.timestamp;
        }

        block_intervals_sum += (latest_block.header.timestamp - last_timestamp) as f64;

        Ok(Self {
            block_production_interval_seconds: (block_intervals_sum / (BLOCKS_RANGE + 1) as f64)
                .floor() as u64,
            rate_limiter,
            client: rpc_provider,
        })
    }

    pub async fn fetch_latest_safe_block(&self) -> Result<LightBlock, FetchLatestSafeBlockError> {
        self.rate_limiter.until_ready().await;

        let latest_block = self
            .client
            .get_block(BlockId::safe(), BlockTransactionsKind::Hashes)
            .await
            .map_err(FetchLatestSafeBlockError::Fetch)?;
        if let Some(block) = latest_block {
            Ok(LightBlock {
                number: block.header.number as i64,
                timestamp: DateTime::from_timestamp(block.header.timestamp as i64, 0)
                    .ok_or(FetchLatestSafeBlockError::ConvertTimestamp(
                        block.header.timestamp,
                    ))?
                    .naive_utc(),
            })
        } else {
            Err(FetchLatestSafeBlockError::None)
        }
    }

    pub async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
    ) -> Result<LightBlock, FetchBlockAtError> {
        let latest_safe_block = self.fetch_latest_safe_block().await?;

        if latest_safe_block.timestamp == timestamp {
            return Ok(latest_safe_block);
        }

        let delta_seconds = (latest_safe_block.timestamp - timestamp).num_seconds();
        if delta_seconds < 0 {
            return Err(FetchBlockAtError::InTheFuture(
                timestamp,
                latest_safe_block.timestamp,
            ));
        }

        let predicted_block_number = latest_safe_block.number as u64
            - (delta_seconds as u64 / self.block_production_interval_seconds);

        self.rate_limiter.until_ready().await;
        let blocks = fetch_blocks_in_range(
            self.client.client(),
            predicted_block_number - BLOCKS_RANGE / 2,
            predicted_block_number + BLOCKS_RANGE / 2,
        )
        .await?;

        let timestamp_unix = timestamp.and_utc().timestamp() as u64;
        for block in blocks.into_iter().rev() {
            if block.header.timestamp <= timestamp_unix {
                return if timestamp_unix - block.header.timestamp
                    >= self.block_production_interval_seconds
                {
                    Err(FetchBlockAtError::NoBlock(timestamp))
                } else {
                    Ok(LightBlock {
                        number: block.header.number as i64,
                        timestamp: DateTime::from_timestamp(block.header.timestamp as i64, 0)
                            .ok_or(FetchBlockAtError::ConvertTimestamp(block.header.timestamp))?
                            .naive_utc(),
                    })
                };
            }
        }

        Err(FetchBlockAtError::NoBlock(timestamp))
    }
}

#[derive(Error, Debug)]
pub enum FetchBlocksInRangeError {
    #[error("Invalid range: from ({0}) >= to ({1})")]
    InvalidRange(u64, u64),
    #[error("Could not add block by number {0} to batch to compute block production rate")]
    AddBlockByNumberToBatch(u64, #[source] RpcError<TransportErrorKind>),
    #[error(
        "Could not fetch latest {BLOCKS_RANGE} blocks from RPC to compute block production rate"
    )]
    FetchRange(#[source] RpcError<TransportErrorKind>),
    #[error("Could not fetch block by number from RPC to compute block production rate")]
    FetchByNumber(#[source] RpcError<TransportErrorKind>),
}

async fn fetch_blocks_in_range(
    client: &RpcClientInner,
    from_number: u64,
    to_number: u64,
) -> Result<Vec<Block>, FetchBlocksInRangeError> {
    if from_number >= to_number {
        return Err(FetchBlocksInRangeError::InvalidRange(
            from_number,
            to_number,
        ));
    }

    let mut batch = BatchRequest::new(client);
    let mut futures = FuturesUnordered::<_>::new();
    for i in from_number..to_number {
        futures.push(
            batch
                .add_call("eth_getBlockByNumber", &(format!("0x{:x}", i), false))
                .map_err(|err| FetchBlocksInRangeError::AddBlockByNumberToBatch(i, err))?,
        );
    }

    batch
        .send()
        .await
        .map_err(FetchBlocksInRangeError::FetchRange)?;

    let mut blocks = Vec::with_capacity((to_number - from_number) as usize);
    while let Some(res) = futures.next().await {
        let block: Block = res.map_err(FetchBlocksInRangeError::FetchByNumber)?;
        blocks.push(block);
    }

    Ok(blocks)
}
