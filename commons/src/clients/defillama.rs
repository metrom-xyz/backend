use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    sync::Arc,
    time::Duration,
};

use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use serde::Deserialize;
use thiserror::Error;

use crate::types::BigDecimal;

use super::get_retryable_http_client;

const TIMEOUT: Duration = Duration::from_secs(2);
const COINS_API_URL: &str = "https://coins.llama.fi";
const REQUESTS_PER_SECOND: u32 = 5;

#[derive(Error, Debug)]
pub enum FetchPricesError {
    #[error("Could not get token prices from DefiLlama")]
    Network(#[source] reqwest_middleware::Error),
    #[error("Could not deserialize DefiLlama answer")]
    Deserialize(#[source] reqwest::Error),
}

#[derive(Deserialize)]
struct TokenPriceResponse {
    price: BigDecimal,
}

#[derive(Deserialize)]
struct TokenPricesResponse {
    coins: HashMap<String, TokenPriceResponse>,
}

#[derive(Clone)]
pub struct DefiLlamaClient {
    client: Arc<reqwest_middleware::ClientWithMiddleware>,
    rate_limiter:
        Arc<RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>>,
}

impl DefiLlamaClient {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: Arc::new(get_retryable_http_client(TIMEOUT)?),
            rate_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(REQUESTS_PER_SECOND).unwrap(),
            ))),
        })
    }

    pub async fn fetch_prices(
        &self,
        ids: HashSet<String>,
    ) -> Result<HashMap<String, BigDecimal>, FetchPricesError> {
        let url = format!(
            "{}/prices/current/{}?searchWidth=10m",
            COINS_API_URL,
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
