use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::Context;
use metrom_commons::clients::coingecko::CoingeckoClient;
use moka::future::Cache;

pub struct CoingeckoResolver {
    cache: Cache<String, f64>,
    coingecko_ids: HashSet<String>,
    coingecko_client: CoingeckoClient,
}

impl CoingeckoResolver {
    pub fn new(
        cache_ttl: Duration,
        coingecko_ids: HashSet<String>,
        coingecko_client: CoingeckoClient,
    ) -> Self {
        Self {
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            coingecko_ids,
            coingecko_client,
        }
    }

    pub async fn resolve(&self) -> anyhow::Result<HashMap<String, f64>> {
        let mut resolved = HashMap::new();

        let mut requires_refetching = false;
        for coingecko_id in &self.coingecko_ids {
            if let Some(cached_price) = self.cache.get(coingecko_id).await {
                resolved.insert(coingecko_id.clone(), cached_price);
            } else {
                requires_refetching = true;
                break;
            }
        }

        if !requires_refetching {
            return Ok(resolved);
        }

        for (id, usd_price) in self
            .coingecko_client
            .fetch_prices(self.coingecko_ids.clone())
            .await
            .context("Could not fetch base token USD prices from Coingecko")?
            .into_iter()
        {
            self.cache.insert(id.clone(), usd_price).await;
            resolved.insert(id, usd_price);
        }

        Ok(resolved)
    }
}
