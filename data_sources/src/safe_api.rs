use std::{num::NonZeroU32, time::Duration};

use anyhow::Context;
use chrono::NaiveDateTime;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::address::Address,
};

use crate::traits::{DataSource, multisigs::MultisigsDataSource};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RPS: u32 = 5;

pub struct SafeApiClient {
    url: String,
    api_key: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl SafeApiClient {
    pub fn new(url: String, api_key: String) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            url: url.trim_end_matches("/").into(),
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(MAX_RPS).unwrap())),
        })
    }
}

#[async_trait::async_trait]
impl DataSource for SafeApiClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        // we assume the Safe API to always be ready
        Ok(true)
    }
}

#[async_trait::async_trait]
impl MultisigsDataSource for SafeApiClient {
    async fn is_multisig(&self, address: Address) -> anyhow::Result<bool> {
        self.rate_limiter.until_ready().await;
        let status = self
            .client
            .get(format!("{}/api/v1/safes/{}", self.url, address))
            .bearer_auth(self.api_key.clone())
            .send()
            .await
            .with_context(|| format!("Could not fetch multisig status for address {address}"))?
            .status();

        if status.is_success() {
            Ok(true)
        } else if status.as_u16() == 404 {
            Ok(false)
        } else {
            Err(anyhow::anyhow!(
                "Could not determine multisig status for address {address}: status {status}",
            ))
        }
    }
}
