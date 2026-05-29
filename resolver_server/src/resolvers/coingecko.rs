use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::Context;
use metrom_commons::{
    clients::coingecko::CoingeckoClient,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use moka::future::Cache;

pub struct CoingeckoResolver {
    base_token_cache: Cache<String, f64>,
    contract_cache: Cache<(ChainType, i32, Address), f64>,
    onchain_cache: Cache<(ChainType, i32, Address), f64>,
    pool_reserves_in_usd_cache: Cache<(ChainType, i32, Address), f64>,
    coingecko_ids: HashSet<String>,
    platform_ids: ByChainTypeAndId<String>,
    geckoterminal_ids: ByChainTypeAndId<String>,
    coingecko_client: CoingeckoClient,
}

impl CoingeckoResolver {
    pub fn new(
        cache_ttl: Duration,
        coingecko_ids: HashSet<String>,
        platform_ids: ByChainTypeAndId<String>,
        geckoterminal_ids: ByChainTypeAndId<String>,
        coingecko_client: CoingeckoClient,
    ) -> Self {
        Self {
            base_token_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            contract_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            onchain_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            pool_reserves_in_usd_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            coingecko_ids,
            platform_ids,
            geckoterminal_ids,
            coingecko_client,
        }
    }

    pub async fn resolve(&self) -> anyhow::Result<HashMap<String, f64>> {
        let mut resolved = HashMap::new();

        let mut requires_refetching = false;
        for coingecko_id in &self.coingecko_ids {
            if let Some(cached_price) = self.base_token_cache.get(coingecko_id).await {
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
            self.base_token_cache.insert(id.clone(), usd_price).await;
            resolved.insert(id, usd_price);
        }

        Ok(resolved)
    }

    pub async fn resolve_token_prices_by_contract(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let platform_id = match self
            .platform_ids
            .get(&chain_type)
            .and_then(|by_id| by_id.get(&chain_id))
        {
            Some(id) => id,
            None => return Ok(resolved),
        };

        let mut unresolved = HashSet::new();
        for address in addresses {
            if let Some(cached_price) = self
                .contract_cache
                .get(&(chain_type, chain_id, address))
                .await
            {
                resolved.insert(address, cached_price);
            } else {
                unresolved.insert(address);
            }
        }

        if unresolved.is_empty() {
            return Ok(resolved);
        }

        let prices = self
            .coingecko_client
            .fetch_token_prices_by_contract(platform_id, unresolved)
            .await
            .context("Could not fetch token prices by contract from Coingecko")?;

        for (address, price) in prices {
            self.contract_cache
                .insert((chain_type, chain_id, address), price)
                .await;
            resolved.insert(address, price);
        }

        Ok(resolved)
    }

    pub async fn resolve_token_prices_onchain(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let network = match self
            .geckoterminal_ids
            .get(&chain_type)
            .and_then(|by_id| by_id.get(&chain_id))
        {
            Some(id) => id,
            None => return Ok(resolved),
        };

        let mut unresolved = HashSet::new();
        for address in addresses {
            if let Some(cached_price) = self
                .onchain_cache
                .get(&(chain_type, chain_id, address))
                .await
            {
                resolved.insert(address, cached_price);
            } else {
                unresolved.insert(address);
            }
        }

        if unresolved.is_empty() {
            return Ok(resolved);
        }

        let prices = self
            .coingecko_client
            .fetch_token_prices_onchain(network, unresolved)
            .await
            .context("Could not fetch token prices by address from Coingecko on-chain")?;

        for (address, price) in prices {
            self.onchain_cache
                .insert((chain_type, chain_id, address), price)
                .await;
            resolved.insert(address, price);
        }

        Ok(resolved)
    }

    pub async fn resolve_pool_reserves_in_usd_onchain(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let network = match self
            .geckoterminal_ids
            .get(&chain_type)
            .and_then(|by_id| by_id.get(&chain_id))
        {
            Some(id) => id,
            None => return Ok(resolved),
        };

        let mut unresolved = HashSet::new();
        for address in addresses {
            if let Some(cached) = self
                .pool_reserves_in_usd_cache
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

        let reserves = self
            .coingecko_client
            .fetch_pool_reserves_in_usd_onchain(network, unresolved)
            .await
            .context("Could not fetch pool reserves from Coingecko on-chain")?;

        for (address, reserve) in reserves {
            self.pool_reserves_in_usd_cache
                .insert((chain_type, chain_id, address), reserve)
                .await;
            resolved.insert(address, reserve);
        }

        Ok(resolved)
    }
}
