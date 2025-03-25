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
    block_production_interval_millis: u64,
    rate_limiter: DefaultDirectRateLimiter,
    client: Arc<MetromProvider>,
}

#[mockall::automock]
impl RpcBlocksClient {
    pub async fn new(
        rpc_provider: Arc<MetromProvider>,
        block_production_interval_millis: u64,
        max_rps: u32,
    ) -> Result<Self, NewError> {
        Ok(Self {
            block_production_interval_millis,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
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

        let delta_millis = (latest_safe_block.timestamp - timestamp).num_milliseconds();
        if delta_millis < 0 {
            return Err(FetchBlockAtError::InTheFuture(
                timestamp,
                latest_safe_block.timestamp,
            ));
        }

        let predicted_block_number = latest_safe_block.number as u64
            - (delta_millis as u64 / self.block_production_interval_millis);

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
                let millis_since_timestamp = (timestamp_unix - block.header.timestamp) * 1_000;

                return if millis_since_timestamp >= self.block_production_interval_millis {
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

#[cfg(test)]
mod test {
    use crate::clients::get_chain_http_provider;

    use super::*;

    #[tokio::test]
    async fn test_fetch_block_at() {
        let client = RpcBlocksClient::new(
            Arc::new(get_chain_http_provider(1, "https://eth.llamarpc.com".into()).unwrap()),
            12_000,
            3,
        )
        .await
        .unwrap();

        let block_timestamp = DateTime::from_timestamp(1742893307, 0).unwrap().naive_utc();

        let block = client.fetch_block_at(block_timestamp).await.unwrap();

        assert_eq!(block.number, 22122894);
        assert_eq!(block.timestamp, block_timestamp);

        // in the following test we check that even if the timestamp is after the block's timestamp
        // by a few second (as long as it doesn't cross over the next block's timestamp), the block
        // is found too
        let later_timestamp = DateTime::from_timestamp(1742893311, 0).unwrap().naive_utc();

        let block = client.fetch_block_at(later_timestamp).await.unwrap();

        assert_eq!(block.number, 22122894);
        assert_eq!(block.timestamp, block_timestamp);

        // in the following test we check that a later timestamp that crosses over to the new block
        // makes the algorithm pick that new block
        let even_later_timestamp = DateTime::from_timestamp(1742893320, 0).unwrap().naive_utc();

        let block = client.fetch_block_at(even_later_timestamp).await.unwrap();

        assert_eq!(block.number, 22122895);
        assert_eq!(
            block.timestamp,
            DateTime::from_timestamp(1742893319, 0).unwrap().naive_utc()
        );
    }
}
