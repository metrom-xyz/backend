use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    time::Duration,
};

use anyhow::Context;
use chrono::NaiveDateTime;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use serde::Deserialize;

use crate::clients::RetryableReqwestClient;

use super::get_retryable_http_client;

const TIMEOUT: Duration = Duration::from_secs(10);
const REQUESTS_PER_SECOND: u32 = 5;

pub const DEFILLAMA_COINS_API_URL: &str = "https://coins.llama.fi";

#[derive(Deserialize)]
struct TokenPriceResponse {
    price: f64,
}

#[derive(Deserialize)]
struct TokenPricesResponse {
    coins: HashMap<String, TokenPriceResponse>,
}

pub struct DefiLlamaClient {
    base_url: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl DefiLlamaClient {
    pub fn new(base_url: String) -> anyhow::Result<Self> {
        Ok(Self {
            base_url,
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
            .send()
            .await
            .context("Could not get token prices from DefiLlama")?
            .json::<TokenPricesResponse>()
            .await
            .context("Could not deserialize DefiLlama's response")?
            .coins
            .into_iter()
            .fold(HashMap::new(), |mut map, (id, wrapped_price)| {
                map.insert(id, wrapped_price.price);
                map
            }))
    }

    pub async fn fetch_prices(&self, ids: HashSet<String>) -> anyhow::Result<HashMap<String, f64>> {
        self.fetch_prices_inner(format!(
            "{}/prices/current/{}",
            self.base_url,
            ids.into_iter().collect::<Vec<String>>().join(",")
        ))
        .await
    }

    pub async fn fetch_historical_prices(
        &self,
        timestamp: NaiveDateTime,
        ids: HashSet<String>,
    ) -> anyhow::Result<HashMap<String, f64>> {
        self.fetch_prices_inner(format!(
            "{}/prices/historical/{}/{}",
            self.base_url,
            timestamp.and_utc().timestamp(),
            ids.into_iter().collect::<Vec<String>>().join(",")
        ))
        .await
    }
}
