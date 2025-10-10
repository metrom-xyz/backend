use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use anyhow::Context;
use metrom_commons::{
    clients::defillama::DefiLlamaClient,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use moka::future::Cache;

pub struct DefiLlamaResolver {
    cache: Cache<(ChainType, i32, Address), f64>,
    client: DefiLlamaClient,
    chain_ids: ByChainTypeAndId<String>,
}

impl DefiLlamaResolver {
    pub fn new(
        cache_ttl: Duration,
        client: DefiLlamaClient,
        chain_ids: ByChainTypeAndId<String>,
    ) -> Self {
        Self {
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            client,
            chain_ids,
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

        let defillama_chain_id = self
            .chain_ids
            .get(&chain_type)
            .with_context(|| format!("Could not find chain ids for chain with type {chain_type}"))?
            .get(&chain_id)
            .with_context(|| {
                format!(
                    "Could not find chain ids for chain with type {chain_type} and id {chain_id}"
                )
            })?;

        let mut params = HashMap::new();
        params.insert(defillama_chain_id.clone(), unresolved);
        let prices = self
            .client
            .fetch_prices(params)
            .await
            .context("Could not resolve token prices on DefiLlama")?.remove(defillama_chain_id).with_context(|| format!("Could not resolve token prices on DefiLlama: no tokens resolved for chain with DefiLlama id {}", defillama_chain_id))?;

        for (address, price) in prices {
            resolved.insert(address, price);
            self.cache
                .insert((chain_type, chain_id, address), price)
                .await;
        }

        Ok(resolved)
    }
}
