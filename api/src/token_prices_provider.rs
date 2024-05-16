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
use metrom_commons::{Address, BigDecimal};
use serde::Deserialize;
use thiserror::Error;
use tokio::sync::Mutex;

use crate::cache::Cache;

const DEFILLAMA_API_TIMEOUT: Duration = Duration::from_secs(2);
const DEFILLAMA_API_COINS_URL: &str = "https://coins.llama.fi";
const DEFILLAMA_API_RPS: u32 = 5;
const DEFILLAMA_CACHE_DURATION: Duration = Duration::from_secs(60 * 5);

#[derive(Error, Debug)]
pub enum NewProviderError {
    #[error("Could not construct inner reqwest client")]
    Client(#[source] reqwest::Error),
}

#[derive(Error, Debug)]
pub enum GetMultipleTokenPricesError {
    #[error("Could not get token prices from DefiLlama")]
    Network(#[source] reqwest::Error),
    #[error("Could not deserialize DefiLlama answer")]
    Deserialize(#[source] reqwest::Error),
    #[error("Could not parse address fro string {0}")]
    ParseAddress(String, #[source] rustc_hex::FromHexError),
}

#[derive(Deserialize)]
struct TokenPriceResponse {
    price: BigDecimal,
}

#[derive(Deserialize)]
struct TokenPricesResponse {
    coins: HashMap<String, TokenPriceResponse>,
}

// FIXME: super important, this currently only works properly on ONE CHAIN. I.e. it
// caches all the pool info by address without regard of the chain where the pool lives in,
// so it could be a problem. Refactor this so that it takes in all the subgraph clients for all the chains
// and so that the cache is multi-layered (chain id -> pool address -> pool info)

#[derive(Clone)]
pub struct TokenPricesProvider {
    client: Arc<reqwest::Client>,
    rate_limiter:
        Arc<RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>>,
    cache: Arc<Mutex<Cache<Address, BigDecimal>>>,
}

impl TokenPricesProvider {
    pub fn new() -> Result<Self, NewProviderError> {
        Ok(Self {
            client: Arc::new(
                reqwest::Client::builder()
                    .timeout(DEFILLAMA_API_TIMEOUT)
                    .build()
                    .map_err(NewProviderError::Client)?,
            ),
            rate_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(DEFILLAMA_API_RPS).unwrap(),
            ))),
            cache: Arc::new(Mutex::new(Cache::new(DEFILLAMA_CACHE_DURATION))),
        })
    }

    pub async fn fetch_multiple_unique_token_prices(
        &mut self,
        chain_name: String,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, BigDecimal>, GetMultipleTokenPricesError> {
        let mut prices = HashMap::new();

        let mut path_segments = Vec::new();
        for address in addresses.into_iter() {
            if let Some(cached_price) = self.cache.lock().await.get(&address) {
                prices.insert(address, cached_price);
            } else {
                path_segments.push(format!("{chain_name}:{address}"));
            }
        }

        if path_segments.is_empty() {
            Ok(prices)
        } else {
            let url = format!(
                "{}/prices/current/{}?searchWidth=10m",
                DEFILLAMA_API_COINS_URL,
                path_segments.join(","),
            );

            self.rate_limiter.until_ready().await;
            let response = self
                .client
                .get(url)
                .send()
                .await
                .map_err(GetMultipleTokenPricesError::Network)?
                .json::<TokenPricesResponse>()
                .await
                .map_err(GetMultipleTokenPricesError::Deserialize)?;

            let prefix = format!("{chain_name}:");
            for (prefixed_address, wrapped_price) in response.coins.into_iter() {
                let address = prefixed_address.replace(&prefix, "");
                let address = address
                    .parse::<Address>()
                    .map_err(|err| GetMultipleTokenPricesError::ParseAddress(address, err))?;
                self.cache
                    .lock()
                    .await
                    .set(address, wrapped_price.price.clone());
                prices.insert(address, wrapped_price.price);
            }

            Ok(prices)
        }
    }
}
