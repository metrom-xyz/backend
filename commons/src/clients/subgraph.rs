use std::{fmt::Debug, num::NonZeroU32, time::Duration};

use backoff::{ExponentialBackoff, ExponentialBackoffBuilder};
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

use super::{
    RETRY_POLICY_MAX_RETRY_BOUND_SECONDS, RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS,
    RETRY_POLICY_MIN_RETRY_BOUND_SECONDS,
};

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

pub struct SubgraphClient {
    http: reqwest::Client,
    url: reqwest::Url,
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
    backoff: ExponentialBackoff,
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
            backoff: ExponentialBackoffBuilder::new()
                .with_initial_interval(RETRY_POLICY_MIN_RETRY_BOUND_SECONDS)
                .with_max_interval(RETRY_POLICY_MAX_RETRY_BOUND_SECONDS)
                .with_max_elapsed_time(Some(RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS))
                .build(),
        })
    }

    pub async fn query<
        V: QueryVariables + Serialize + Debug,
        Q: QueryFragment<VariablesFields = V::Fields> + DeserializeOwned,
    >(
        &self,
        query: Operation<Q, V>,
    ) -> Result<Q, SubgraphQueryError> {
        backoff::future::retry(self.backoff.clone(), || async {
            self.rate_limiter.until_ready().await;
            let response = self
                .http
                .post(self.url.clone())
                .json(&query)
                .send()
                .await
                .map_err(|err| backoff::Error::Transient {
                    err: SubgraphQueryError::Network(err),
                    retry_after: None,
                })?
                .json::<GraphQlResponse<Q>>()
                .await
                .map_err(|err| backoff::Error::Transient {
                    err: SubgraphQueryError::Deserialize(err),
                    retry_after: None,
                })?;

            if let Some(errors) = response.errors {
                Err(backoff::Error::Transient {
                    err: SubgraphQueryError::Errors(errors),
                    retry_after: None,
                })?
            }

            response.data.ok_or(backoff::Error::Transient {
                err: SubgraphQueryError::NoData,
                retry_after: None,
            })
        })
        .await
    }
}
