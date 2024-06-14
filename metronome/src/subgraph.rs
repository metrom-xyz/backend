#[cynic::schema("amm-subgraph")]
mod amm_subgraph_schema {}

#[cynic::schema("blocks-subgraph")]
mod blocks_subgraph_schema {}

#[cynic::schema("metrom-subgraph")]
mod metrom_subgraph_schema {}

mod amm;
mod blocks;
mod metrom;

use std::{fmt::Debug, num::NonZeroU32, time::Duration};

use cynic::{impl_scalar, GraphQlError, GraphQlResponse, Operation, QueryFragment, QueryVariables};
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use metrom_commons::types::{Address, BigInt, BigUint, Bytes, Bytes32};
use reqwest::IntoUrl;
use serde::{de::DeserializeOwned, Serialize};
use thiserror::Error;

impl_scalar!(Bytes, amm_subgraph_schema::Bytes);
impl_scalar!(Bytes, blocks_subgraph_schema::Bytes);
impl_scalar!(Bytes, metrom_subgraph_schema::Bytes);

impl_scalar!(Bytes32, amm_subgraph_schema::Bytes);
impl_scalar!(Bytes32, blocks_subgraph_schema::Bytes);
impl_scalar!(Bytes32, metrom_subgraph_schema::Bytes);

impl_scalar!(Address, amm_subgraph_schema::Bytes);
impl_scalar!(Address, blocks_subgraph_schema::Bytes);
impl_scalar!(Address, metrom_subgraph_schema::Bytes);

impl_scalar!(BigInt, amm_subgraph_schema::BigInt);
impl_scalar!(BigInt, blocks_subgraph_schema::BigInt);
impl_scalar!(BigInt, metrom_subgraph_schema::BigInt);

impl_scalar!(BigUint, amm_subgraph_schema::BigInt);
impl_scalar!(BigUint, blocks_subgraph_schema::BigInt);
impl_scalar!(BigUint, metrom_subgraph_schema::BigInt);

#[cfg(test)]
pub use metrom::MockMetromSubgraph;

#[derive(Error, Debug)]
pub enum SubgraphClientError {
    #[error("Could not build HTTP client")]
    HttpClient(#[source] reqwest::Error),
    #[error("Could not parse URL")]
    Url(#[source] reqwest::Error),
}

#[derive(Error, Debug)]
pub enum SubgraphQueryError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Failed to deserialize response")]
    Deserialize(#[source] reqwest::Error),
    #[error("Errors in GraphQL response")]
    Errors(Vec<GraphQlError>),
    #[error("No data in GraphQL response")]
    NoData,
}

struct SubgraphClient {
    http: reqwest::Client,
    url: reqwest::Url,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl SubgraphClient {
    pub fn new<U: IntoUrl>(
        url: U,
        timeout: Duration,
        rps: u32,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            http: reqwest::Client::builder()
                .timeout(timeout)
                .build()
                .map_err(SubgraphClientError::HttpClient)?,
            url: url.into_url().map_err(SubgraphClientError::Url)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(rps).unwrap())),
        })
    }

    async fn query<
        V: QueryVariables + Serialize + Debug,
        Q: QueryFragment<VariablesFields = V::Fields> + DeserializeOwned,
    >(
        &self,
        query: Operation<Q, V>,
    ) -> Result<Q, SubgraphQueryError> {
        tracing::debug!(
            "Sending subgraph query to {}: {} {:?}",
            self.url,
            query.query,
            query.variables
        );

        self.rate_limiter.until_ready().await;
        let response = self
            .http
            .post(self.url.clone())
            .json(&query)
            .send()
            .await
            .map_err(SubgraphQueryError::Network)?
            .json::<GraphQlResponse<Q>>()
            .await
            .map_err(SubgraphQueryError::Deserialize)?;

        if let Some(errors) = response.errors {
            Err(SubgraphQueryError::Errors(errors))?
        }

        response.data.ok_or(SubgraphQueryError::NoData)
    }
}

pub use amm::{
    AmmSubgraph, AmmSubgraphClient, FetchInitialCampaignPositionsError, FetchPoolTickAtBlockError,
    FetchPoolUpdatesInRangeError,
};

#[cfg(test)]
pub use amm::MockAmmSubgraph;

pub use blocks::{BlocksSubgraph, BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError};

#[cfg(test)]
pub use blocks::MockBlocksSubgraph;

pub use metrom::{
    FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError, MetromSubgraph,
    MetromSubgraphClient,
};
