use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::Context;
use metrom_commons::{
    clients::covalent::CovalentPricesClient,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use moka::future::Cache;

pub struct CovalentResolver {
    cache: Cache<(ChainType, i32, Address), f64>,
    client: CovalentPricesClient,
    chain_slugs: ByChainTypeAndId<String>,
}

impl CovalentResolver {
    pub fn new(
        cache_ttl: Duration,
        client: CovalentPricesClient,
        chain_slugs: ByChainTypeAndId<String>,
    ) -> Self {
        Self {
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            client,
            chain_slugs,
        }
    }

    pub async fn resolve(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let chain_slug = match self
            .chain_slugs
            .get(&chain_type)
            .and_then(|by_id| by_id.get(&chain_id))
        {
            Some(slug) => slug,
            None => return Ok(resolved),
        };

        let mut unresolved = HashSet::new();
        for address in addresses {
            if let Some(cached_price) = self.cache.get(&(chain_type, chain_id, address)).await {
                resolved.insert(address, cached_price);
            } else {
                unresolved.insert(address);
            }
        }

        if unresolved.is_empty() {
            return Ok(resolved);
        }

        let prices = self
            .client
            .fetch_prices(chain_slug, unresolved)
            .await
            .context("Could not resolve token prices on Covalent")?;

        for (address, price) in prices {
            resolved.insert(address, price);
            self.cache
                .insert((chain_type, chain_id, address), price)
                .await;
        }

        Ok(resolved)
    }
}
