use std::{fmt::Debug, num::NonZeroU32, time::Duration};

use cynic::{GraphQlError, GraphQlResponse, Operation, QueryFragment, QueryVariables};
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use reqwest::IntoUrl;
use serde::{de::DeserializeOwned, Serialize};
use thiserror::Error;

use super::get_retryable_http_client;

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
    Network(#[source] reqwest_middleware::Error),
    #[error("Failed to deserialize response")]
    Deserialize(#[source] reqwest::Error),
    #[error("Errors in GraphQL response")]
    Errors(Vec<GraphQlError>),
    #[error("No data in GraphQL response")]
    NoData,
}

pub struct SubgraphClient {
    http: reqwest_middleware::ClientWithMiddleware,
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
            http: get_retryable_http_client(timeout).map_err(SubgraphClientError::HttpClient)?,
            url: url.into_url().map_err(SubgraphClientError::Url)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(rps).unwrap())),
        })
    }

    pub async fn query<
        V: QueryVariables + Serialize + Debug,
        Q: QueryFragment<VariablesFields = V::Fields> + DeserializeOwned,
    >(
        &self,
        query: Operation<Q, V>,
    ) -> Result<Q, SubgraphQueryError> {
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
