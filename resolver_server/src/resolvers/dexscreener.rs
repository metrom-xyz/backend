use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::Context;
use metrom_commons::{
    clients::dexscreener::{DexScreenerClient, DexScreenerPool},
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use moka::future::Cache;

pub struct DexScreenerResolver {
    prices_cache: Cache<(ChainType, i32, Address), f64>,
    pools_cache: Cache<(ChainType, i32, Address), DexScreenerPool>,
    chain_ids: ByChainTypeAndId<String>,
    dexscreener_client: DexScreenerClient,
}

impl DexScreenerResolver {
    pub fn new(
        cache_ttl: Duration,
        chain_ids: ByChainTypeAndId<String>,
        dexscreener_client: DexScreenerClient,
    ) -> Self {
        Self {
            prices_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            pools_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            chain_ids,
            dexscreener_client,
        }
    }

    pub async fn resolve_token_prices(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let chain = match self
            .chain_ids
            .get(&chain_type)
            .and_then(|by_id| by_id.get(&chain_id))
        {
            Some(slug) => slug,
            None => return Ok(resolved),
        };

        let mut unresolved = HashSet::new();
        for address in addresses {
            if let Some(cached) = self
                .prices_cache
                .get(&(chain_type, chain_id, address))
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

        let prices = self
            .dexscreener_client
            .fetch_token_prices(chain, unresolved)
            .await
            .context("Could not fetch token prices from DexScreener")?;

        for (address, price) in prices {
            self.prices_cache
                .insert((chain_type, chain_id, address), price)
                .await;
            resolved.insert(address, price);
        }

        Ok(resolved)
    }

    pub async fn resolve_pools(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, DexScreenerPool>> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let chain = match self
            .chain_ids
            .get(&chain_type)
            .and_then(|by_id| by_id.get(&chain_id))
        {
            Some(slug) => slug,
            None => return Ok(resolved),
        };

        let mut unresolved = HashSet::new();
        for address in addresses {
            if let Some(cached) = self
                .pools_cache
                .get(&(chain_type, chain_id, address))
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

        let pools = self
            .dexscreener_client
            .fetch_pools(chain, unresolved)
            .await
            .context("Could not fetch pools from DexScreener")?;

        for (address, pool) in pools {
            self.pools_cache
                .insert((chain_type, chain_id, address), pool.clone())
                .await;
            resolved.insert(address, pool);
        }

        Ok(resolved)
    }
}
