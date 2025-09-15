use std::num::NonZeroU32;

use alloy::primitives::B256;
use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::clients::{RetryableReqwestClient, get_retryable_http_client};
use reqwest::IntoUrl;
use serde::{Deserialize, Serialize};
use tracing::Instrument;

use crate::constants::{DATA_MANAGER_MAX_RPS, DATA_MANAGER_TIMEOUT};

#[derive(Serialize, Deserialize)]
struct WrappedHash {
    pub hash: B256,
}

pub struct DataManagerClient {
    url: reqwest::Url,
    bearer: String,
    inner: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

#[cfg_attr(test, mockall::automock)]
impl DataManagerClient {
    pub async fn new<U: IntoUrl + 'static>(url: U, jwt: String) -> anyhow::Result<Self> {
        Ok(Self {
            url: url.into_url()?,
            bearer: format!("Bearer {jwt}"),
            inner: get_retryable_http_client(DATA_MANAGER_TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(DATA_MANAGER_MAX_RPS).unwrap(),
            )),
        })
    }

    pub async fn persist_hash(&self, hash: B256) -> anyhow::Result<()> {
        self.rate_limiter.until_ready().in_current_span().await;
        self.inner
            .post(
                self.url
                    .clone()
                    .join("/data/persistent")
                    .context("Could not construct request URL")?,
            )
            .header("authorization", self.bearer.clone())
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .json(&WrappedHash { hash })
            .send()
            .in_current_span()
            .await
            .context("Could not persist hash")?;

        Ok(())
    }

    pub async fn persist_snapshot<J: Serialize + Sized + 'static>(
        &self,
        snapshot: J,
    ) -> anyhow::Result<B256> {
        self.rate_limiter.until_ready().in_current_span().await;
        Ok(self
            .inner
            .post(
                self.url
                    .clone()
                    .join("/data/snapshots")
                    .context("Could not construct request URL")?,
            )
            .header("authorization", self.bearer.clone())
            .header("accept", "application/json")
            .header("content-type", "application/json")
            .json(&snapshot)
            .send()
            .await
            .context("Could not persist snapshot")?
            .json::<WrappedHash>()
            .in_current_span()
            .await
            .context("Could not deserialize persist leaves response")?
            .hash)
    }
}
