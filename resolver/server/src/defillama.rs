use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    time::Duration,
};

use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use metrom_commons::clients::get_retryable_http_client;
use serde::Deserialize;
use thiserror::Error;

const TIMEOUT: Duration = Duration::from_secs(10);
const REQUESTS_PER_SECOND: u32 = 5;

pub const DEFILLAMA_COINS_API_URL: &str = "https://coins.llama.fi";

#[derive(Error, Debug)]
pub enum FetchPricesError {
    #[error("Could not get token prices from DefiLlama")]
    Network(#[source] reqwest_middleware::Error),
    #[error("Could not deserialize DefiLlama answer")]
    Deserialize(#[source] reqwest::Error),
}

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
    rate_limiter: RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>,
}

impl DefiLlamaClient {
    pub fn new(base_url: String) -> Result<Self, reqwest::Error> {
        Ok(Self {
            base_url,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(REQUESTS_PER_SECOND).unwrap(),
            )),
        })
    }

    pub async fn fetch_prices(
        &self,
        ids: HashSet<String>,
    ) -> Result<HashMap<String, f64>, FetchPricesError> {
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
            .map_err(FetchPricesError::Network)?
            .json::<TokenPricesResponse>()
            .await
            .map_err(FetchPricesError::Deserialize)?
            .coins
            .into_iter()
            .fold(HashMap::new(), |mut map, (id, wrapped_price)| {
                map.insert(id, wrapped_price.price);
                map
            }))
    }
}
