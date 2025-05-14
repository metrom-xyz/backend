use std::{num::NonZeroU32, sync::Arc};

use alloy::{
    eips::{BlockId, BlockNumberOrTag},
    providers::Provider,
    rpc::{
        client::{BatchRequest, RpcClientInner},
        types::eth::Block,
    },
    transports::{RpcError, TransportErrorKind},
};
use chrono::{DateTime, NaiveDateTime};
use futures::{stream::FuturesUnordered, StreamExt};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use thiserror::Error;

use crate::types::LightBlock;

use super::MetromProvider;

const AVERAGE_BLOCK_TIME_MILLIS_RANGE: u64 = 100;

#[derive(Error, Debug)]
pub enum FetchLatestSafeBlockError {
    #[error(transparent)]
    Fetch(#[from] FetchLatestSafeRawBlockError),
    #[error("Could not convert timestamp {0}")]
    ConvertTimestamp(u64),
    #[error("Could not fetch block by number from RPC to compute block production rate")]
    FetchByNumber(#[source] RpcError<TransportErrorKind>),
}

#[derive(Error, Debug)]
pub enum FetchBlockAtError {
    #[error(transparent)]
    CalculateAverageBlockTime(#[from] CalculateAverageBlockTimeError),
    #[error(
        "The given timestamp ({0}) is in the future compared to the latest safe block's ({1})"
    )]
    InTheFuture(u64, u64),
    #[error(transparent)]
    FetchRange(#[from] FetchBlocksInRangeError),
    #[error("Couldn't find block at timestamp {0}")]
    NoBlock(NaiveDateTime),
    #[error("Could not convert block timestamp {0} to DateTime")]
    ConvertTimestamp(u64),
}

pub struct RpcBlocksClient {
    rate_limiter: DefaultDirectRateLimiter,
    client: Arc<MetromProvider>,
    safe_block_offset: u64,
    max_batch_call_size: u64,
}

#[mockall::automock]
impl RpcBlocksClient {
    pub async fn new(
        rpc_provider: Arc<MetromProvider>,
        max_rps: u32,
        safe_block_offset: u64,
        max_batch_call_size: u64,
    ) -> Result<Self, CalculateAverageBlockTimeError> {
        Ok(Self {
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
            client: rpc_provider,
            safe_block_offset,
            max_batch_call_size,
        })
    }

    pub async fn fetch_latest_safe_block(&self) -> Result<LightBlock, FetchLatestSafeBlockError> {
        self.rate_limiter.until_ready().await;
        let raw_block = fetch_latest_safe_raw_block(
            &self.rate_limiter,
            self.client.clone(),
            self.safe_block_offset,
        )
        .await?;

        let number = raw_block.header.number as i64;
        let timestamp = DateTime::from_timestamp(raw_block.header.timestamp as i64, 0)
            .ok_or(FetchLatestSafeBlockError::ConvertTimestamp(
                raw_block.header.timestamp,
            ))?
            .naive_utc();

        Ok(LightBlock { number, timestamp })
    }

    pub async fn fetch_block_at(
        &self,
        timestamp: NaiveDateTime,
    ) -> Result<LightBlock, FetchBlockAtError> {
        let (latest_safe_block, mut average_block_time_millis) =
            fetch_latest_safe_block_and_calculate_average_block_time_millis(
                &self.rate_limiter,
                self.client.clone(),
            )
            .await?;

        let mut reference_block = latest_safe_block.clone();
        let timestamp_unix = timestamp.and_utc().timestamp() as u64;

        loop {
            let delta_millis =
                (timestamp_unix as f64 - reference_block.header.timestamp as f64) * 1000.0;

            let predicted_block_number = reference_block.header.number as f64
                + (delta_millis / average_block_time_millis as f64).round();
            let predicted_block_number = predicted_block_number as u64;

            self.rate_limiter.until_ready().await;
            let blocks = fetch_blocks_in_range(
                self.client.client(),
                predicted_block_number - self.max_batch_call_size / 2,
                (predicted_block_number + self.max_batch_call_size / 2)
                    .min(latest_safe_block.header.number),
            )
            .await?;
            for block in blocks.iter().rev() {
                if block.header.timestamp <= timestamp_unix {
                    let millis_since_timestamp = (timestamp_unix - block.header.timestamp) * 1_000;
                    if millis_since_timestamp <= average_block_time_millis {
                        return Ok(LightBlock {
                            number: block.header.number as i64,
                            timestamp: DateTime::from_timestamp(block.header.timestamp as i64, 0)
                                .ok_or(FetchBlockAtError::ConvertTimestamp(block.header.timestamp))?
                                .naive_utc(),
                        });
                    }
                }
            }

            let last_block = blocks.last().cloned().unwrap();
            average_block_time_millis =
                calculate_average_block_time_millis(&last_block, &reference_block)?;
            reference_block = last_block;
        }
    }
}

#[derive(Error, Debug)]
pub enum CalculateAverageBlockTimeError {
    #[error(transparent)]
    FetchLatestSafeRawBlock(#[from] FetchLatestSafeRawBlockError),
    #[error("Could not fetch block with number {0}")]
    FetchBlockByNumber(u64, #[source] RpcError<TransportErrorKind>),
    #[error("No block with number {0} in chain")]
    NoBlockByNumber(u64),
}

async fn fetch_latest_safe_block_and_calculate_average_block_time_millis(
    rate_limiter: &DefaultDirectRateLimiter,
    rpc_provider: Arc<MetromProvider>,
) -> Result<(Block, u64), CalculateAverageBlockTimeError> {
    rate_limiter.until_ready().await;
    let latest_fetched_raw_block = rpc_provider
        .get_block(BlockId::latest())
        .await
        .map_err(FetchLatestSafeRawBlockError::Fetch)?
        .ok_or(FetchLatestSafeRawBlockError::NoBlock)?;

    let previous_block_number =
        latest_fetched_raw_block.header.number - AVERAGE_BLOCK_TIME_MILLIS_RANGE;

    rate_limiter.until_ready().await;

    let previous_block = rpc_provider
        .get_block_by_number(BlockNumberOrTag::Number(previous_block_number))
        .await
        .map_err(|err| {
            CalculateAverageBlockTimeError::FetchBlockByNumber(previous_block_number, err)
        })?
        .ok_or(CalculateAverageBlockTimeError::NoBlockByNumber(
            previous_block_number,
        ))?;

    let average_block_time_millis =
        calculate_average_block_time_millis(&previous_block, &latest_fetched_raw_block)?;

    Ok((latest_fetched_raw_block, average_block_time_millis))
}

fn calculate_average_block_time_millis(
    block0: &Block,
    block1: &Block,
) -> Result<u64, CalculateAverageBlockTimeError> {
    let blocks_amount = block0.header.number.abs_diff(block1.header.number) as f64;
    let seconds_amount = block0.header.timestamp.abs_diff(block1.header.timestamp) as f64;
    Ok(((seconds_amount / blocks_amount) * 1000.0).round() as u64)
}

#[derive(Error, Debug)]
pub enum FetchLatestSafeRawBlockError {
    #[error("Could not fetch latest safe block from RPC")]
    Fetch(#[source] RpcError<TransportErrorKind>),
    #[error("No latest safe block for chain")]
    NoBlock,
}

async fn fetch_latest_safe_raw_block(
    rate_limiter: &DefaultDirectRateLimiter,
    rpc_provider: Arc<MetromProvider>,
    offset: u64,
) -> Result<Block, FetchLatestSafeRawBlockError> {
    rate_limiter.until_ready().await;

    let latest_block = rpc_provider
        .get_block(BlockId::latest())
        .await
        .map_err(FetchLatestSafeRawBlockError::Fetch)?
        .ok_or(FetchLatestSafeRawBlockError::NoBlock)?;

    let latest_safe_block_number = latest_block.header.number - offset;

    rate_limiter.until_ready().await;

    rpc_provider
        .get_block_by_number(BlockNumberOrTag::Number(latest_safe_block_number))
        .await
        .map_err(FetchLatestSafeRawBlockError::Fetch)?
        .ok_or(FetchLatestSafeRawBlockError::NoBlock)
}

#[derive(Error, Debug)]
pub enum FetchBlocksInRangeError {
    #[error("Invalid range: from ({0}) >= to ({1})")]
    InvalidRange(u64, u64),
    #[error("Could not add block by number {0} to batch to compute block production rate")]
    AddBlockByNumberToBatch(u64, #[source] RpcError<TransportErrorKind>),
    #[error("Could not fetch latest blocks from RPC to compute block production rate")]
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
    use std::time::Duration;

    use crate::clients::get_chain_http_provider;

    use super::*;

    #[tokio::test]
    async fn test_fetch_block_at_mainnet() {
        let rate_limiter = RateLimiter::direct(Quota::per_second(NonZeroU32::new(3).unwrap()));

        let rpc_provider =
            Arc::new(get_chain_http_provider(1, "https://eth.llamarpc.com".into()).unwrap());

        let reference_raw_block =
            fetch_latest_safe_raw_block(&rate_limiter, rpc_provider.clone(), 10)
                .await
                .unwrap();
        let reference_block = rpc_provider
            .get_block_by_number(BlockNumberOrTag::Number(
                reference_raw_block.header.number - 100,
            ))
            .await
            .unwrap()
            .unwrap();

        let client = RpcBlocksClient::new(rpc_provider, 3, 10, 15).await.unwrap();

        let reference_block_timestamp =
            DateTime::from_timestamp(reference_block.header.timestamp as i64, 0)
                .unwrap()
                .naive_utc();

        let block = client
            .fetch_block_at(reference_block_timestamp)
            .await
            .unwrap();

        assert_eq!(block.number, reference_block.header.number as i64);
        assert_eq!(block.timestamp, reference_block_timestamp);

        // in the following test we check that even if the timestamp is after the block's timestamp
        // by a few second (as long as it doesn't cross over the next block's timestamp), the block
        // is found too
        let later_timestamp = reference_block_timestamp + Duration::from_secs(6);

        let block = client.fetch_block_at(later_timestamp).await.unwrap();

        assert_eq!(block.number, reference_block.header.number as i64);
        assert_eq!(block.timestamp, reference_block_timestamp);

        // in the following test we check that a later timestamp that crosses over to the new block
        // makes the algorithm pick that new block
        let even_later_timestamp = reference_block_timestamp + Duration::from_secs(14);

        let block = client.fetch_block_at(even_later_timestamp).await.unwrap();

        assert_eq!(block.number, (reference_block.header.number + 1) as i64);
    }

    #[tokio::test]
    async fn test_fetch_block_sei() {
        let rpc_provider =
            Arc::new(get_chain_http_provider(1329, "https://evm-rpc.sei-apis.com".into()).unwrap());

        let client = RpcBlocksClient::new(rpc_provider, 3, 10, 15).await.unwrap();

        let reference_block_timestamp =
            DateTime::from_timestamp(1746437400, 0).unwrap().naive_utc();

        let block = client
            .fetch_block_at(reference_block_timestamp)
            .await
            .unwrap();

        assert_eq!(block.number, 145637406);
        assert_eq!(
            block.timestamp,
            DateTime::from_timestamp(1746437400, 0).unwrap().naive_utc()
        );
    }
}
