use std::{num::NonZeroU32, pin::Pin};

use async_stream::try_stream;
use ethers::utils::hex::{FromHexError, ToHexExt};
use futures::Stream;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use num_bigint::ParseBigIntError;
use num_traits::ToPrimitive;
use thiserror::Error;

use crate::{
    commons::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    db::{self, models::Position},
};

use super::{
    queries::{
        pool_id, pool_non_zero_liquidity_positions_at_block, pool_tick_at_block,
        pool_updates_in_blocks_range, PoolId, PoolNonZeroLiquidityPositionsAtBlock,
        PoolTickAtBlock, PoolUpdatesInBlocksRange,
    },
    SubgraphClientError,
};

#[derive(Error, Debug)]
pub enum FetchOwnsPoolError {
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
}

#[derive(Error, Debug)]
pub enum FetchPoolTickAtBlockError {
    #[error("Invalid block number {0}")]
    InvalidBlockNumber(db::BigUint),
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("No pool found")]
    NoPool,
    #[error("Error while parsing string {0} to tick")]
    ParseTick(String, #[source] ParseBigIntError),
}

#[derive(Error, Debug)]
pub enum StreamPoolNonZeroLiquidityPositionsAtBlockError {
    #[error("Invalid block number {0}")]
    InvalidBlockNumber(db::BigUint),
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Error while parsing string {0} to subgraph id")]
    ParseSubgraphId(String, #[source] FromHexError),
    #[error("Error while parsing string {0} to owner")]
    ParseOwner(String, #[source] rustc_hex::FromHexError),
    #[error("Error while parsing string {0} to lower tick")]
    ParseLowerTick(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to upper tick")]
    ParseUpperTick(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to liquidity")]
    ParseLiquidity(String, #[source] ParseBigIntError),
}

#[derive(Error, Debug)]
pub enum StreamPoolUpdatesInBlocksRangeError {
    #[error("Invalid block number {0}")]
    InvalidBlockNumber(db::BigUint),
    #[error("Network error")]
    Network(#[from] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Error while parsing string {0} to block number")]
    ParseBlockNumber(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to tick")]
    ParseTick(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to position update owner")]
    ParseOwner(String, #[source] rustc_hex::FromHexError),
    #[error("Error while parsing string {0} to position subgraph id")]
    ParseSubgraphId(String, #[source] FromHexError),
    #[error("Error while parsing string {0} to lower tick")]
    ParseLowerTick(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to upper tick")]
    ParseUpperTick(String, #[source] ParseBigIntError),
    #[error("Error while parsing string {0} to delta")]
    ParseDelta(String, #[source] ParseBigIntError),
    #[error("Uknown pool update encountered: {0:?}")]
    UnknownUpdate(pool_updates_in_blocks_range::PoolUpdatesInBlocksRangeUpdates),
}

pub struct SubgraphPosition {
    pub chain_id: db::BigUint,
    pub subgraph_id: Vec<u8>,
    pub owner: db::Address,
    pub direct: bool,
    pub lower_tick: db::BigInt,
    pub upper_tick: db::BigInt,
    pub liquidity: db::BigUint,
}

impl SubgraphPosition {
    pub fn to_insertable_position(
        self,
        campaign_address: db::Address,
        update_block: db::BigUint,
    ) -> Position {
        Position {
            chain_id: self.chain_id,
            campaign_address: campaign_address,
            subgraph_id: self.subgraph_id,
            owner: self.owner,
            direct: self.direct,
            lower_tick: self.lower_tick,
            upper_tick: self.upper_tick,
            liquidity: self.liquidity,
            weight: db::BigUint::zero(),
            update_block,
        }
    }
}

pub struct PositionUpdate {
    pub block_number: db::BigUint,
    pub subgraph_id: Vec<u8>,
    pub owner: db::Address,
    pub lower_tick: db::BigInt,
    pub upper_tick: db::BigInt,
    pub direct: bool,
    pub delta: db::BigInt,
}

pub struct TickUpdate {
    pub block_number: db::BigUint,
    pub new_tick: db::BigInt,
}

pub enum PoolUpdate {
    Position(PositionUpdate),
    Tick(TickUpdate),
}

pub struct AmmSubgraphClient {
    pub chain_id: db::BigUint,
    pub amm: String,
    url: reqwest::Url,
    inner: reqwest::Client,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(
        chain_id: db::BigUint,
        amm: String,
        url: U,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            amm,
            url: url
                .into_url()
                .map_err(|err| SubgraphClientError::Url(err))?,
            inner: reqwest::Client::builder()
                .timeout(SUBGRAPH_TIMEOUT)
                .build()
                .map_err(|err| SubgraphClientError::InnerClient(err))?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(SUBGRAPH_MAX_RPS).unwrap(),
            )),
        })
    }

    pub async fn fetch_owns_pool(
        &self,
        pool_address: &db::Address,
    ) -> Result<bool, FetchOwnsPoolError> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<PoolId, _>(
            &self.inner,
            self.url.clone(),
            pool_id::Variables {
                pool_address: pool_address.encode_hex_with_prefix(),
            },
        )
        .await
        .map_err(|err| FetchOwnsPoolError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchOwnsPoolError::Errors(errors))?;
        }

        let pool = response.data.ok_or(FetchOwnsPoolError::NoData)?.pool;

        Ok(pool.is_some())
    }

    #[tracing::instrument(skip_all, fields(pool_address = %pool_address, block_number = %block_number))]
    pub async fn fetch_pool_tick_at_block(
        &self,
        pool_address: &db::Address,
        block_number: &db::BigUint,
    ) -> Result<db::BigInt, FetchPoolTickAtBlockError> {
        self.rate_limiter.until_ready().await;

        let block_number =
            block_number
                .to_i64()
                .ok_or(FetchPoolTickAtBlockError::InvalidBlockNumber(
                    block_number.clone(),
                ))?;

        let response = post_graphql::<PoolTickAtBlock, _>(
            &self.inner,
            self.url.clone(),
            pool_tick_at_block::Variables {
                pool_address: pool_address.encode_hex_with_prefix(),
                block_number: block_number,
            },
        )
        .await
        .map_err(|err| FetchPoolTickAtBlockError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchPoolTickAtBlockError::Errors(errors))?;
        }

        let raw_tick = response
            .data
            .ok_or(FetchPoolTickAtBlockError::NoData)?
            .pool
            .ok_or(FetchPoolTickAtBlockError::NoPool)?
            .tick;

        raw_tick
            .parse::<db::BigInt>()
            .map_err(|err| FetchPoolTickAtBlockError::ParseTick(raw_tick, err))
    }

    pub fn stream_pool_non_zero_liquidity_positions_at_block<'a>(
        &'a self,
        pool: &'a db::Address,
        block_number: &'a db::BigUint,
    ) -> Pin<
        Box<
            impl Stream<
                    Item = Result<
                        SubgraphPosition,
                        StreamPoolNonZeroLiquidityPositionsAtBlockError,
                    >,
                > + 'a,
        >,
    > {
        Box::pin(try_stream! {
            let block_number: i64 = block_number
                .to_i64()
                .ok_or(StreamPoolNonZeroLiquidityPositionsAtBlockError::InvalidBlockNumber(
                    block_number.clone()
                ))?;
            let mut last_id = "".to_owned();

            loop {
                self.rate_limiter.until_ready().await;

                let response = post_graphql::<PoolNonZeroLiquidityPositionsAtBlock, _>(
                    &self.inner,
                    self.url.clone(),
                    pool_non_zero_liquidity_positions_at_block::Variables {
                        pool_address: pool.encode_hex_with_prefix(),
                        block_number,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: last_id.clone()
                    },
                )
                    .await
                    .map_err(|err| StreamPoolNonZeroLiquidityPositionsAtBlockError::Network(
                        err
                    ))?;

                    if let Some(errors) = response.errors {
                        Err(StreamPoolNonZeroLiquidityPositionsAtBlockError::Errors(errors))?;
                    }

                let raw_positions = response.data
                    .ok_or(StreamPoolNonZeroLiquidityPositionsAtBlockError::NoData)?
                    .positions;

                let raw_positions_len = raw_positions.len();
                for raw_position in raw_positions.into_iter() {
                    last_id = raw_position.id.clone();

                    let parsed_subgraph_id = ethers::utils::hex::decode(raw_position.id.clone())
                        .map_err(|err| StreamPoolNonZeroLiquidityPositionsAtBlockError::ParseSubgraphId(
                            raw_position.id,
                            err
                        )
                    )?;

                    let parsed_owner = raw_position
                        .owner
                        .parse::<db::Address>()
                        .map_err(|err| StreamPoolNonZeroLiquidityPositionsAtBlockError::ParseOwner(
                            raw_position.owner,
                            err
                        )
                    )?;

                    let raw_lower_tick = raw_position.lower_tick;
                    let parsed_lower_tick = raw_lower_tick
                        .parse::<db::BigInt>()
                        .map_err(|err| StreamPoolNonZeroLiquidityPositionsAtBlockError::ParseLowerTick(
                            raw_lower_tick,
                            err
                        ))?;

                    let raw_upper_tick = raw_position.upper_tick;
                    let parsed_upper_tick = raw_upper_tick
                        .parse::<db::BigInt>()
                        .map_err(|err| StreamPoolNonZeroLiquidityPositionsAtBlockError::ParseUpperTick(
                            raw_upper_tick,
                            err
                        ))?;

                    let raw_liquidity = raw_position.liquidity;
                    let parsed_liquidity = raw_liquidity
                        .parse::<db::BigUint>()
                        .map_err(|err| StreamPoolNonZeroLiquidityPositionsAtBlockError::ParseLiquidity(
                            raw_liquidity,
                            err
                        ))?;

                    yield SubgraphPosition {
                        chain_id: self.chain_id.clone(),
                        subgraph_id: parsed_subgraph_id,
                        owner: parsed_owner,
                        direct: raw_position.direct,
                        lower_tick: parsed_lower_tick,
                        upper_tick: parsed_upper_tick,
                        liquidity: parsed_liquidity,
                    };
                }

                if raw_positions_len < SUBGRAPH_PAGE_SIZE as usize {
                    break;
                }
            }
        })
    }

    pub fn stream_pool_updates_in_blocks_range<'a>(
        &'a self,
        pool: db::Address,
        from_block: db::BigUint,
        to_block: db::BigUint,
    ) -> Pin<Box<impl Stream<Item = Result<PoolUpdate, StreamPoolUpdatesInBlocksRangeError>> + 'a>>
    {
        Box::pin(try_stream! {
            let from_block: i64 = from_block
                .to_i64()
                .ok_or(StreamPoolUpdatesInBlocksRangeError::InvalidBlockNumber(
                    from_block.clone()
                ))?;
            let to_block: i64 = to_block
                .to_i64()
                .ok_or(StreamPoolUpdatesInBlocksRangeError::InvalidBlockNumber(
                    to_block.clone()
                ))?;

            let mut last_id = "".to_owned();

            loop {
                self.rate_limiter.until_ready().await;

                let response = post_graphql::<PoolUpdatesInBlocksRange, _>(
                    &self.inner,
                    self.url.clone(),
                    pool_updates_in_blocks_range::Variables {
                        from_block,
                        to_block,
                        pool_address: pool.encode_hex_with_prefix(),
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: last_id.clone()
                    },
                )
                    .await
                    .map_err(|err| StreamPoolUpdatesInBlocksRangeError::Network(err))?;

                if let Some(errors) = response.errors {
                    Err(StreamPoolUpdatesInBlocksRangeError::Errors(errors))?;
                }

                let raw_updates = response.data
                    .ok_or(StreamPoolUpdatesInBlocksRangeError::NoData)?
                    .updates;

                let raw_updates_len = raw_updates.len();
                for raw_update in raw_updates.into_iter() {
                    last_id = raw_update.id;

                    let raw_block_number = raw_update.block_number;
                    let parsed_block_number = raw_block_number
                        .parse::<db::BigUint>()
                        .map_err(|err| StreamPoolUpdatesInBlocksRangeError::ParseBlockNumber(
                            raw_block_number,
                            err
                        ))?;

                    if let Some(raw_new_tick) = raw_update.new_tick {
                        let new_tick = raw_new_tick
                            .parse::<db::BigInt>()
                            .map_err(|err| StreamPoolUpdatesInBlocksRangeError::ParseTick(
                                raw_new_tick,
                                err
                            ))?;
                        yield PoolUpdate::Tick(TickUpdate {
                            block_number: parsed_block_number,
                            new_tick
                        });
                    } else if let (Some(raw_liquidity_delta), Some(raw_position)) = (raw_update.liquidity_delta, raw_update.position) {
                        let parsed_subgraph_id = ethers::utils::hex::decode(raw_position.id.clone())
                            .map_err(|err| StreamPoolUpdatesInBlocksRangeError::ParseSubgraphId(
                                raw_position.id,
                                err
                            )
                        )?;

                        let parsed_owner = raw_position
                            .owner
                            .parse::<db::Address>()
                            .map_err(|err| StreamPoolUpdatesInBlocksRangeError::ParseOwner(
                                raw_position.owner,
                                err
                            ))?;

                        let raw_lower_tick = raw_position.lower_tick;
                        let parsed_lower_tick = raw_lower_tick
                            .parse::<db::BigInt>()
                            .map_err(|err| StreamPoolUpdatesInBlocksRangeError::ParseLowerTick(
                                raw_lower_tick,
                                err
                            ))?;

                        let raw_upper_tick = raw_position.upper_tick;
                        let parsed_upper_tick = raw_upper_tick
                            .parse::<db::BigInt>()
                            .map_err(|err| StreamPoolUpdatesInBlocksRangeError::ParseUpperTick(
                                raw_upper_tick,
                                err
                            ))?;

                        let parsed_liquidity_delta = raw_liquidity_delta
                            .parse::<db::BigInt>()
                            .map_err(|err| StreamPoolUpdatesInBlocksRangeError::ParseDelta(
                                raw_liquidity_delta,
                                err
                            ))?;

                        yield PoolUpdate::Position(PositionUpdate {
                            block_number: parsed_block_number,
                            subgraph_id: parsed_subgraph_id,
                            owner: parsed_owner,
                            lower_tick: parsed_lower_tick,
                            upper_tick: parsed_upper_tick,
                            direct: raw_position.direct,
                            delta: parsed_liquidity_delta
                        });
                    }
                }

                if raw_updates_len < SUBGRAPH_PAGE_SIZE as usize {
                    break;
                }
            }
        })
    }
}
