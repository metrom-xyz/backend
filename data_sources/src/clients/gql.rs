use std::{fmt::Debug, num::NonZeroU32, str::Utf8Error, time::Duration};

use backoff::{ExponentialBackoff, ExponentialBackoffBuilder};
use cynic::{GraphQlError, GraphQlResponse, Operation, QueryFragment, QueryVariables};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::constants::{
    RETRY_POLICY_MAX_RETRY_BOUND_SECONDS, RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS,
    RETRY_POLICY_MIN_RETRY_BOUND_SECONDS,
};
use reqwest_middleware::reqwest::{IntoUrl, header::HeaderMap};
use serde::{Serialize, de::DeserializeOwned};
use thiserror::Error;

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RPS: u32 = 5;

#[derive(Error, Debug)]
pub enum GqlClientError {
    #[error("Could not build HTTP client")]
    HttpClient(#[source] reqwest_middleware::reqwest::Error),
    #[error("Could not parse URL")]
    Url(#[source] reqwest_middleware::reqwest::Error),
}

#[derive(Error, Debug)]
pub enum GqlQueryError {
    #[error("Network error")]
    Network(#[source] reqwest_middleware::reqwest::Error),
    #[error("Failed to deserialize response to bytes")]
    DeserializeBytes(#[source] reqwest_middleware::reqwest::Error),
    #[error("Failed to deserialize response to text")]
    DeserializeText(#[source] Utf8Error),
    #[error("Failed to deserialize response")]
    Deserialize(#[source] reqwest_middleware::reqwest::Error),
    #[error("The call failed, not a valid GQL response: {0}")]
    NoGQL(String, #[source] serde_json::Error),
    #[error("Errors in GraphQL response: {0:?}")]
    Errors(Vec<GraphQlError>),
    #[error("No data in GraphQL response")]
    NoData,
}

pub struct GqlClient {
    http: reqwest_middleware::reqwest::Client,
    url: reqwest_middleware::reqwest::Url,
    rate_limiter: DefaultDirectRateLimiter,
    backoff: ExponentialBackoff,
}

impl GqlClient {
    pub fn new_with_headers<U: IntoUrl>(
        url: U,
        default_headers: HeaderMap,
    ) -> Result<Self, GqlClientError> {
        Ok(Self {
            http: reqwest_middleware::reqwest::Client::builder()
                .timeout(TIMEOUT)
                .default_headers(default_headers)
                .build()
                .map_err(GqlClientError::HttpClient)?,
            url: url.into_url().map_err(GqlClientError::Url)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(MAX_RPS).unwrap())),
            backoff: ExponentialBackoffBuilder::new()
                .with_initial_interval(RETRY_POLICY_MIN_RETRY_BOUND_SECONDS)
                .with_max_interval(RETRY_POLICY_MAX_RETRY_BOUND_SECONDS)
                .with_max_elapsed_time(Some(RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS))
                .build(),
        })
    }

    pub fn new<U: IntoUrl>(url: U) -> Result<Self, GqlClientError> {
        Self::new_with_headers(url, HeaderMap::new())
    }

    pub async fn query<
        V: QueryVariables + Serialize + Debug,
        Q: QueryFragment<VariablesFields = V::Fields> + DeserializeOwned,
    >(
        &self,
        query: Operation<Q, V>,
    ) -> Result<Q, GqlQueryError> {
        backoff::future::retry(self.backoff.clone(), || async {
            self.rate_limiter.until_ready().await;
            let response = self
                .http
                .post(self.url.clone())
                .json(&query)
                .send()
                .await
                .map_err(|err| backoff::Error::Transient {
                    err: GqlQueryError::Network(err),
                    retry_after: None,
                })?;

            let bytes = response
                .bytes()
                .await
                .map_err(|err| backoff::Error::Transient {
                    err: GqlQueryError::DeserializeBytes(err),
                    retry_after: None,
                })?;

            match serde_json::from_slice::<GraphQlResponse<Q>>(&bytes) {
                Ok(response) => {
                    if let Some(errors) = response.errors {
                        Err(backoff::Error::Transient {
                            err: GqlQueryError::Errors(errors),
                            retry_after: None,
                        })?
                    }

                    response.data.ok_or(backoff::Error::Transient {
                        err: GqlQueryError::NoData,
                        retry_after: None,
                    })
                }
                Err(err) => {
                    let text =
                        std::str::from_utf8(&bytes).map_err(|err| backoff::Error::Transient {
                            err: GqlQueryError::DeserializeText(err),
                            retry_after: None,
                        })?;

                    Err(backoff::Error::Transient {
                        err: GqlQueryError::NoGQL(text.into(), err),
                        retry_after: None,
                    })
                }
            }
        })
        .await
    }
}
