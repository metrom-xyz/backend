use std::{num::NonZeroU32, time::Duration};

use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::clients::{RetryableReqwestClient, get_retryable_http_client};
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(10);
const REQUESTS_PER_SECOND: u32 = 5;

#[derive(Debug, Deserialize)]
struct Transaction {
    timestamp: String, // microseconds since epoch
}

pub struct NodeApiClient {
    base_url: String,
    api_key: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl NodeApiClient {
    pub fn new(base_url: String, api_key: String) -> anyhow::Result<Self> {
        Ok(Self {
            base_url,
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(REQUESTS_PER_SECOND).unwrap(),
            )),
        })
    }

    pub async fn fetch_timestamp_at_version(&self, version: u64) -> anyhow::Result<NaiveDateTime> {
        self.rate_limiter.until_ready().await;
        let response = self
            .client
            .get(format!(
                "{}/v1/transactions/by_version/{}",
                self.base_url, version
            ))
            .bearer_auth(self.api_key.clone())
            .send()
            .await
            .with_context(|| format!("Could not get transaction with version {version}"))?;

        let status = response.status();
        let body = response
            .text()
            .await
            .with_context(|| "Could not read response body")?;

        let tx: Transaction = serde_json::from_str(&body).with_context(|| {
            format!(
                "Could not deserialize transaction by version {version} - status: {status}. body: {body}"
            )
        })?;

        let timestamp_micros: i64 = tx.timestamp.parse()?;

        let timestamp_micros = DateTime::from_timestamp_micros(timestamp_micros)
            .with_context(|| {
                format!("Could not build DateTime from microseconds timestamp {timestamp_micros}")
            })?
            .naive_utc();

        Ok(timestamp_micros)
    }
}
