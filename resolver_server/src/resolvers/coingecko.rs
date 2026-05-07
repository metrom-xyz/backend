use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::Context;
use metrom_commons::{clients::coingecko::CoingeckoClient, types::address::Address};
use moka::future::Cache;

pub struct CoingeckoResolver {
    prices_cache: Cache<String, f64>,
    market_caps_cache: Cache<(String, Address), f64>,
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
            prices_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            market_caps_cache: Cache::builder()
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
            if let Some(cached_price) = self.prices_cache.get(coingecko_id).await {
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
            self.prices_cache.insert(id.clone(), usd_price).await;
            resolved.insert(id, usd_price);
        }

        Ok(resolved)
    }

    /// USD market caps (with FDV fallback) for `addresses` on `network` —
    /// `network` must be a CoinGecko/GeckoTerminal on-chain network id (e.g.
    /// `eth`, `base`, `arbitrum`).
    ///
    /// Addresses without a CoinGecko market cap (and no FDV fallback) are
    /// omitted from the returned map.
    pub async fn resolve_market_caps(
        &self,
        network: &str,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let mut resolved: HashMap<Address, f64> = HashMap::new();
        let mut unresolved: HashSet<Address> = HashSet::new();

        for address in addresses {
            if let Some(cached) = self
                .market_caps_cache
                .get(&(network.to_string(), address))
                .await
            {
                resolved.insert(address, cached);
            } else {
                unresolved.insert(address);
            }
        }

        if unresolved.is_empty() {
            return Ok(resolved);
        }

        let fetched = self
            .coingecko_client
            .fetch_market_caps(network, unresolved)
            .await
            .with_context(|| {
                format!("Could not fetch market caps from CoinGecko on network {network}")
            })?;

        for (address, market_cap) in fetched {
            self.market_caps_cache
                .insert((network.to_string(), address), market_cap)
                .await;
            resolved.insert(address, market_cap);
        }

        Ok(resolved)
    }
}
