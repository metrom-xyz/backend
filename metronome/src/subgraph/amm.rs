use std::num::NonZeroU32;

use async_trait::async_trait;
use chrono::NaiveDateTime;
use ethers::utils::hex::ToHexExt;
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use metrom_commons::{
    Address, AddressFromBytesError, BigInt, BigUint, Bytes, Campaign, Pool, Position,
};
use num_traits::ToPrimitive;
use thiserror::Error;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    types::{PoolUpdate, PoolUpdatePayload, PositionUpdate, TickUpdate},
    utils::{get_elapsed_seconds, GetElapsedSecondsError},
};

use super::{
    queries::{
        pool_id, pool_non_zero_liquidity_positions_at_block, pool_tick_at_block,
        pool_updates_in_range, PoolId, PoolNonZeroLiquidityPositionsAtBlock, PoolTickAtBlock,
        PoolUpdatesInRange,
    },
    SubgraphClientError,
};

#[derive(Error, Debug)]
pub enum FetchOwnsPoolError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
}

#[derive(Error, Debug)]
pub enum FetchPoolTickAtBlockError {
    #[error("Invalid block number {0}")]
    InvalidBlockNumber(BigUint),
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("No pool found")]
    NoPool,
}

#[derive(Error, Debug)]
pub enum FetchInitialCampaignPositionsAtBlockError {
    #[error("Invalid block number {0}")]
    InvalidBlockNumber(BigUint),
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Error while converting bytes to owner address")]
    ConvertOwner(#[source] AddressFromBytesError),
    #[error("Error while converting negative liquidity value {0} to big uint")]
    NegativeLiquidity(BigInt),
}

#[derive(Error, Debug)]
pub enum FetchPoolUpdatesInRangeError {
    #[error("Invalid time range given: to comes before from")]
    InvalidRange(#[source] GetElapsedSecondsError),
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Error while parsing string {0} to block time")]
    ParseBlockTimestamp(String, #[source] chrono::ParseError),
    #[error("Error while converting bytes to update's position owner")]
    ConvertOwner(#[source] AddressFromBytesError),
    #[error("Uknown pool update encountered")]
    UnknownUpdate,
}

#[async_trait]
pub trait AsyncAmmSubgraphOps {
    async fn fetch_owns_pool(&self, pool_address: &Address) -> Result<bool, FetchOwnsPoolError>;

    async fn fetch_pool_tick_at_block(
        &self,
        pool: &Address,
        block_number: &BigUint,
    ) -> Result<BigInt, FetchPoolTickAtBlockError>;

    async fn fetch_initial_campaign_positions_at_block(
        &self,
        campaign: &Campaign,
        pool: &Pool,
        block_number: &BigUint,
    ) -> Result<Vec<Position>, FetchInitialCampaignPositionsAtBlockError>;

    async fn fetch_pool_updates_in_range(
        &self,
        pool: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<PoolUpdate>, FetchPoolUpdatesInRangeError>;
}

pub trait SyncAmmSubgraphOps {
    fn chain_id(&self) -> BigUint;

    fn amm(&self) -> String;
}

pub trait AmmSubgraphOps: AsyncAmmSubgraphOps + SyncAmmSubgraphOps + Send + Sync + 'static {}

pub struct AmmSubgraphClient {
    chain_id: BigUint,
    amm: String,
    url: reqwest::Url,
    inner: reqwest::Client,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(
        chain_id: BigUint,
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
}

impl AmmSubgraphOps for AmmSubgraphClient {}

#[async_trait]
impl AsyncAmmSubgraphOps for AmmSubgraphClient {
    async fn fetch_owns_pool(&self, pool: &Address) -> Result<bool, FetchOwnsPoolError> {
        self.rate_limiter.until_ready().await;
        let response = post_graphql::<PoolId, _>(
            &self.inner,
            self.url.clone(),
            pool_id::Variables { pool: pool.into() },
        )
        .await
        .map_err(|err| FetchOwnsPoolError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchOwnsPoolError::Errors(errors))?;
        }

        let pool = response.data.ok_or(FetchOwnsPoolError::NoData)?.pool;

        Ok(pool.is_some())
    }

    #[tracing::instrument(skip_all, fields(pool_address = %pool, block_number = %block_number))]
    async fn fetch_pool_tick_at_block(
        &self,
        pool: &Address,
        block_number: &BigUint,
    ) -> Result<BigInt, FetchPoolTickAtBlockError> {
        let block_number =
            block_number
                .to_i64()
                .ok_or(FetchPoolTickAtBlockError::InvalidBlockNumber(
                    block_number.clone(),
                ))?;

        self.rate_limiter.until_ready().await;
        let response = post_graphql::<PoolTickAtBlock, _>(
            &self.inner,
            self.url.clone(),
            pool_tick_at_block::Variables {
                pool: pool.encode_hex_with_prefix(),
                block: block_number,
            },
        )
        .await
        .map_err(|err| FetchPoolTickAtBlockError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchPoolTickAtBlockError::Errors(errors))?;
        }

        Ok(response
            .data
            .ok_or(FetchPoolTickAtBlockError::NoData)?
            .pool
            .ok_or(FetchPoolTickAtBlockError::NoPool)?
            .tick)
    }

    async fn fetch_initial_campaign_positions_at_block(
        &self,
        campaign: &Campaign,
        pool: &Pool,
        block_number: &BigUint,
    ) -> Result<Vec<Position>, FetchInitialCampaignPositionsAtBlockError> {
        let block_number_param = block_number.to_i64().ok_or(
            FetchInitialCampaignPositionsAtBlockError::InvalidBlockNumber(block_number.clone()),
        )?;

        let mut positions = vec![];
        let mut last_id = Bytes::empty();

        loop {
            self.rate_limiter.until_ready().await;
            let response = post_graphql::<PoolNonZeroLiquidityPositionsAtBlock, _>(
                &self.inner,
                self.url.clone(),
                pool_non_zero_liquidity_positions_at_block::Variables {
                    pool: pool.address.encode_hex_with_prefix(),
                    block: block_number_param,
                    page: SUBGRAPH_PAGE_SIZE,
                    last_id: last_id.clone(),
                },
            )
            .await
            .map_err(|err| FetchInitialCampaignPositionsAtBlockError::Network(err))?;

            if let Some(errors) = response.errors {
                Err(FetchInitialCampaignPositionsAtBlockError::Errors(errors))?;
            }

            let raw_positions = response
                .data
                .ok_or(FetchInitialCampaignPositionsAtBlockError::NoData)?
                .positions;

            let raw_positions_len = raw_positions.len();
            last_id = if raw_positions_len > 0 {
                raw_positions.last().unwrap().id.clone()
            } else {
                Bytes::empty()
            };

            for raw_position in raw_positions.into_iter() {
                let owner: Address = raw_position
                    .owner
                    .try_into()
                    .map_err(FetchInitialCampaignPositionsAtBlockError::ConvertOwner)?;

                let liquidity = raw_position.liquidity.to_biguint().ok_or(
                    FetchInitialCampaignPositionsAtBlockError::NegativeLiquidity(
                        raw_position.liquidity,
                    ),
                )?;

                positions.push(Position {
                    chain_id: self.chain_id.clone(),
                    campaign_id: campaign.id.clone(),
                    id: raw_position.id,
                    owner,
                    direct: raw_position.direct,
                    lower_tick: raw_position.lower_tick,
                    upper_tick: raw_position.upper_tick,
                    liquidity,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<PoolUpdate>, FetchPoolUpdatesInRangeError> {
        get_elapsed_seconds(from, to).map_err(FetchPoolUpdatesInRangeError::InvalidRange)?;

        let mut updates = vec![];
        let mut last_id = Bytes::empty();

        loop {
            self.rate_limiter.until_ready().await;
            let response = post_graphql::<PoolUpdatesInRange, _>(
                &self.inner,
                self.url.clone(),
                pool_updates_in_range::Variables {
                    from: from.and_utc().timestamp(),
                    to: to.and_utc().timestamp(),
                    pool: pool.into(),
                    page: SUBGRAPH_PAGE_SIZE,
                    last_id,
                },
            )
            .await
            .map_err(|err| FetchPoolUpdatesInRangeError::Network(err))?;

            if let Some(errors) = response.errors {
                Err(FetchPoolUpdatesInRangeError::Errors(errors))?;
            }

            let raw_updates = response
                .data
                .ok_or(FetchPoolUpdatesInRangeError::NoData)?
                .updates;

            let raw_updates_len = raw_updates.len();
            last_id = if raw_updates_len > 0 {
                raw_updates.last().unwrap().id.clone()
            } else {
                Bytes::empty()
            };

            for raw_update in raw_updates.into_iter() {
                let timestamp_string = raw_update.block.timestamp.to_string();
                let timestamp =
                    NaiveDateTime::parse_from_str(&timestamp_string, "%s").map_err(|err| {
                        FetchPoolUpdatesInRangeError::ParseBlockTimestamp(timestamp_string, err)
                    })?;

                if let Some(new_tick) = raw_update.new_tick {
                    updates.push(PoolUpdate {
                        timestamp,
                        payload: PoolUpdatePayload::Tick(TickUpdate { new_tick }),
                    });
                } else if let (Some(liquidity_delta), Some(raw_position)) =
                    (raw_update.liquidity_delta, raw_update.position)
                {
                    // FIXME: for now direct positions are ignored, address this once direct
                    // positions are supported
                    if raw_position.direct {
                        continue;
                    }

                    let owner: Address = raw_position
                        .owner
                        .try_into()
                        .map_err(FetchPoolUpdatesInRangeError::ConvertOwner)?;

                    updates.push(PoolUpdate {
                        timestamp,
                        payload: PoolUpdatePayload::Position(PositionUpdate {
                            id: raw_position.id,
                            owner,
                            lower_tick: raw_position.lower_tick,
                            upper_tick: raw_position.upper_tick,
                            direct: raw_position.direct,
                            delta: liquidity_delta,
                        }),
                    });
                } else {
                    Err(FetchPoolUpdatesInRangeError::UnknownUpdate)?;
                }
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(updates)
    }
}

impl SyncAmmSubgraphOps for AmmSubgraphClient {
    fn chain_id(&self) -> BigUint {
        self.chain_id.clone()
    }

    fn amm(&self) -> String {
        self.amm.clone()
    }
}

#[cfg(test)]
mockall::mock! {
    pub AmmSubgraphClient {}

    impl AmmSubgraphOps for AmmSubgraphClient {}

    #[async_trait]
    impl AsyncAmmSubgraphOps for AmmSubgraphClient {
        async fn fetch_owns_pool(&self, pool_address: &Address) -> Result<bool, FetchOwnsPoolError>;

        async fn fetch_pool_tick_at_block(
            &self,
            pool_address: &Address,
            block_number: &BigUint,
        ) -> Result<BigInt, FetchPoolTickAtBlockError>;

        async fn fetch_initial_campaign_positions_at_block(
            &self,
            campaign: &Campaign,
            pool: &Pool,
            block_number: &BigUint,
        ) -> Result<Vec<Position>, FetchInitialCampaignPositionsAtBlockError>;

        async fn fetch_pool_updates_in_range(
            &self,
            pool: Address,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> Result<Vec<PoolUpdate>, FetchPoolUpdatesInRangeError>;
    }

    impl SyncAmmSubgraphOps for AmmSubgraphClient {
        fn chain_id(&self) -> BigUint;

        fn amm(&self) -> String;
    }
}
