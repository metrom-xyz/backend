use std::{fmt::Debug, num::NonZeroU32, time::Duration};

use anyhow::{Context, Result};
use cynic::{GraphQlResponse, Operation, QueryFragment, QueryVariables};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::clients::{RetryableReqwestClient, get_retryable_http_client};
use serde::{Serialize, de::DeserializeOwned};

pub struct SuiGraphqlClient {
    client: RetryableReqwestClient,
    url: String,
    rate_limiter: DefaultDirectRateLimiter,
}

impl SuiGraphqlClient {
    pub fn new(url: impl Into<String>, timeout: Duration, max_rps: u32) -> Result<Self> {
        let max_rps = NonZeroU32::new(max_rps).context("GraphQL max requests per second must be > 0")?;
        Ok(Self {
            client: get_retryable_http_client(timeout)
                .context("Could not build GraphQL HTTP client")?,
            url: url.into(),
            rate_limiter: RateLimiter::direct(Quota::per_second(max_rps)),
        })
    }

    pub async fn run<V, Q>(&self, operation: Operation<Q, V>) -> Result<Q>
    where
        V: QueryVariables + Serialize,
        Q: QueryFragment<VariablesFields = V::Fields> + DeserializeOwned + Debug,
    {
        self.rate_limiter.until_ready().await;
        let response: GraphQlResponse<Q> = self
            .client
            .post(&self.url)
            .json(&operation)
            .send()
            .await
            .context("GraphQL request failed")?
            .json()
            .await
            .context("Could not decode GraphQL response")?;
        if let Some(errors) = response.errors {
            anyhow::bail!("GraphQL query returned errors: {errors:?}");
        }
        response
            .data
            .context("GraphQL response is missing the data field")
    }
}
