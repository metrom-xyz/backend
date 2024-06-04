use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use metrom_commons::{
    clients::defillama::{DefiLlamaClient, FetchPricesError},
    types::{Address, BigDecimal},
};
use thiserror::Error;
use tokio::sync::Mutex;

use crate::cache::Cache;

const CACHE_DURATION: Duration = Duration::from_secs(60 * 5);

#[derive(Error, Debug)]
pub enum GetMultipleTokenPricesError {
    #[error("Could not fetch token prices from DefiLlama")]
    DefiLlama(#[source] FetchPricesError),
    #[error("Could not parse address fro string {0}")]
    ParseAddress(String, #[source] rustc_hex::FromHexError),
}

#[derive(Clone)]
pub struct TokenPricesProvider {
    defillama_client: Arc<DefiLlamaClient>,
    cache: Arc<Mutex<HashMap<String, Cache<Address, BigDecimal>>>>,
}

impl TokenPricesProvider {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            defillama_client: Arc::new(DefiLlamaClient::new()?),
            cache: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn fetch_multiple_unique_token_prices(
        &mut self,
        chain_name: String,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, BigDecimal>, GetMultipleTokenPricesError> {
        let mut prices = HashMap::new();

        let mut defillama_ids = HashSet::new();

        {
            // block used to drop the mutex guard after the loop is done
            let mut cache = self.cache.lock().await;
            for address in addresses.into_iter() {
                if let Some(cached_price) = cache
                    .entry(chain_name.clone())
                    .or_insert(Cache::new(CACHE_DURATION))
                    .get(&address)
                {
                    prices.insert(address, cached_price);
                } else {
                    defillama_ids.insert(format!("{chain_name}:{address}"));
                }
            }
        }

        if defillama_ids.is_empty() {
            Ok(prices)
        } else {
            let response = self
                .defillama_client
                .fetch_prices(defillama_ids)
                .await
                .map_err(GetMultipleTokenPricesError::DefiLlama)?;

            let prefix = format!("{chain_name}:");
            let mut cache = self.cache.lock().await;
            let chain_cache = cache
                .entry(chain_name.clone())
                .or_insert(Cache::new(CACHE_DURATION));
            for (id, price) in response.into_iter() {
                let address = id.replace(&prefix, "");
                let address = address
                    .parse::<Address>()
                    .map_err(|err| GetMultipleTokenPricesError::ParseAddress(address, err))?;
                chain_cache.set(address, price.clone());
                prices.insert(address, price);
            }

            Ok(prices)
        }
    }
}
