use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use metrom_commons::{
    clients::defillama::{DefiLlamaClient, FetchPricesError},
    types::BigDecimal,
};
use thiserror::Error;
use tokio::sync::Mutex;

use crate::cache::Cache;

const CACHE_DURATION: Duration = Duration::from_secs(60 * 3);

#[derive(Error, Debug)]
pub enum GetMultipleTokenPricesError {
    #[error("Could not fetch token prices from DefiLlama")]
    DefiLlama(#[source] FetchPricesError),
}

#[derive(Clone)]
pub struct TokenPricesProvider {
    defillama_client: Arc<DefiLlamaClient>,
    cache: Arc<Mutex<Cache<String, BigDecimal>>>,
}

impl TokenPricesProvider {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            defillama_client: Arc::new(DefiLlamaClient::new()?),
            cache: Arc::new(Mutex::new(Cache::new(CACHE_DURATION))),
        })
    }

    pub async fn fetch_multiple_unique_token_prices(
        &mut self,
        ids: HashSet<String>,
    ) -> Result<HashMap<String, BigDecimal>, GetMultipleTokenPricesError> {
        let mut prices = HashMap::new();

        let mut defillama_ids = HashSet::new();

        {
            // block used to drop the mutex guard after the loop is done
            let cache = self.cache.lock().await;
            for id in ids.into_iter() {
                let defillama_id = match resolve_defillama_id(id.clone()) {
                    Ok(defillama_id) => defillama_id,
                    Err(err) => {
                        tracing::error!(error = ?err, "Error while resolving raw DefiLlama id {id}, skipping token price fetching for this item");
                        continue;
                    }
                };

                if let Some(cached_price) = cache.get(&defillama_id) {
                    prices.insert(id, cached_price);
                } else {
                    defillama_ids.insert(defillama_id);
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

            let mut cache = self.cache.lock().await;
            for (id, price) in response.into_iter() {
                let defillama_id = match resolve_defillama_id(id.clone()) {
                    Ok(defillama_id) => defillama_id,
                    Err(err) => {
                        tracing::error!(error = ?err, "Error while resolving raw DefiLlama id {id}, skipping token price feetching for this item");
                        continue;
                    }
                };

                cache.set(defillama_id, price.clone());
                prices.insert(id, price);
            }

            Ok(prices)
        }
    }
}

#[derive(Error, Debug)]
enum ResolveDefiLlamaIdError {
    #[error("No prefix for DefiLlama id {0}")]
    Prefix(String),
    #[error("No postfix for DefiLlama id {0}")]
    Postfix(String),
}

fn resolve_defillama_id(id: String) -> Result<String, ResolveDefiLlamaIdError> {
    let splittable_id = id.clone();
    let mut split = splittable_id.split(':');

    let sanitized_prefix = split
        .next()
        .ok_or(ResolveDefiLlamaIdError::Prefix(id.clone()))?
        .to_owned()
        .to_lowercase();

    let sanitized_postfix = split
        .next()
        .ok_or(ResolveDefiLlamaIdError::Postfix(id))?
        .to_owned()
        .to_lowercase();

    Ok(format!("{sanitized_prefix}:{sanitized_postfix}"))
}
