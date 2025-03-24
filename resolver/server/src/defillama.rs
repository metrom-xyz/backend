use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    time::Duration,
};

use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::clients::get_retryable_http_client;
use serde::Deserialize;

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
    client: reqwest_middleware::ClientWithMiddleware,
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

    pub async fn fetch_prices(&self, ids: HashSet<String>) -> anyhow::Result<HashMap<String, f64>> {
        let url = format!(
            "{}/prices/current/{}",
            self.base_url,
            ids.into_iter().collect::<Vec<String>>().join(",")
        );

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
}
