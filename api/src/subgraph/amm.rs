use std::num::NonZeroU32;

use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use metrom_commons::types::{Address, AddressFromBytesError};
use num_traits::ToPrimitive;
use thiserror::Error;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT},
    types::{self, Token},
};

use super::{
    queries::{pool_info, PoolInfo},
    SubgraphClientError,
};

#[derive(Error, Debug)]
pub enum FetchPoolInfoError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Could not convert bytes to address")]
    ConvertAddress(#[source] AddressFromBytesError),
    #[error("Could not convert bigint to u32")]
    ConvertU32,
}

pub struct AmmSubgraphClient {
    amm: String,
    url: reqwest::Url,
    inner: reqwest::Client,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(amm: String, url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self {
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

    pub async fn fetch_pool_info(
        &self,
        pool: Address,
    ) -> Result<Option<types::PoolInfo>, FetchPoolInfoError> {
        self.rate_limiter.until_ready().await;
        let response = post_graphql::<PoolInfo, _>(
            &self.inner,
            self.url.clone(),
            pool_info::Variables { pool: pool.into() },
        )
        .await
        .map_err(|err| FetchPoolInfoError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchPoolInfoError::Errors(errors))?;
        }

        match response.data.ok_or(FetchPoolInfoError::NoData)?.pool {
            None => Ok(None),
            Some(raw_pool_info) => {
                let token0 = Token {
                    address: raw_pool_info
                        .token0
                        .address
                        .try_into()
                        .map_err(FetchPoolInfoError::ConvertAddress)?,
                    symbol: raw_pool_info.token0.symbol,
                    name: raw_pool_info.token0.name,
                    decimals: raw_pool_info
                        .token0
                        .decimals
                        .to_u32()
                        .ok_or(FetchPoolInfoError::ConvertU32)?,
                };

                let token1 = Token {
                    address: raw_pool_info
                        .token1
                        .address
                        .try_into()
                        .map_err(FetchPoolInfoError::ConvertAddress)?,
                    symbol: raw_pool_info.token1.symbol,
                    name: raw_pool_info.token1.name,
                    decimals: raw_pool_info
                        .token1
                        .decimals
                        .to_u32()
                        .ok_or(FetchPoolInfoError::ConvertU32)?,
                };

                Ok(Some(types::PoolInfo {
                    address: pool,
                    amm: self.amm.clone(),
                    token0,
                    token1,
                }))
            }
        }
    }
}
