use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    time::Duration,
};

use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use serde::Deserialize;

use crate::clients::RetryableReqwestClient;

use super::get_retryable_http_client;

const TIMEOUT: Duration = Duration::from_secs(10);
const REQUESTS_PER_SECOND: u32 = 5;

#[derive(Deserialize)]
struct TokenPriceResponse {
    usd: f64,
}

pub struct CoingeckoClient {
    base_url: String,
    api_key: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl CoingeckoClient {
    pub fn new(api_key: String) -> anyhow::Result<Self> {
        Self::new_with_base_url("https://pro-api.coingecko.com/api/v3".into(), api_key)
    }

    pub fn new_with_base_url(base_url: String, api_key: String) -> anyhow::Result<Self> {
        Ok(Self {
            base_url,
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(REQUESTS_PER_SECOND).unwrap(),
            )),
        })
    }

    async fn fetch_prices_inner(&self, url: String) -> anyhow::Result<HashMap<String, f64>> {
        self.rate_limiter.until_ready().await;
        Ok(self
            .client
            .get(url)
            .header("x-cg-pro-api-key", self.api_key.clone())
            .send()
            .await
            .context("Could not get token prices from Coingecko")?
            .json::<HashMap<String, TokenPriceResponse>>()
            .await
            .context("Could not deserialize Coingecko's response")?
            .into_iter()
            .fold(HashMap::new(), |mut map, (id, wrapped_price)| {
                map.insert(id, wrapped_price.usd);
                map
            }))
    }

    pub async fn fetch_prices(&self, ids: HashSet<String>) -> anyhow::Result<HashMap<String, f64>> {
        self.fetch_prices_inner(format!(
            "{}/simple/price?vs_currencies=usd&ids={}",
            self.base_url,
            ids.into_iter().collect::<Vec<String>>().join(",")
        ))
        .await
    }
}
