use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use anyhow::Context;
use futures::{stream::FuturesUnordered, StreamExt, TryFutureExt};
use metrom_commons::{subgraphs::liquity_v2::LiquityV2SubgraphClient, utils::humanize_u256};
use metrom_resolver_commons::LiquityV2Collateral;
use moka::future::Cache;

use crate::resolvers::prices::PricesResolver;

// TODO: to improve caching here we could store the full list of collateral addresses
// for a brand in a cache, and then use that to fetch the cached collaterals from the
// collaterals cache. This is because in case there's no collateral address filter in
// the resolve request, we just don't look up in the cache (because the collaterals cache
// is indexed by brand and collateral address, but we don't know the full list of collateral
// addresses for a brand beforehand)

pub struct LiquityV2Resolver {
    chain_id: i32,
    cache: Cache<(String, Address), LiquityV2Collateral>,
    liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
}

impl LiquityV2Resolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
    ) -> Self {
        Self {
            chain_id,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
            liquity_v2_subgraph_clients,
        }
    }

    pub async fn resolve_collaterals(
        &self,
        brands_and_collaterals: HashMap<String, HashSet<Address>>,
        prices_resolver: &PricesResolver,
    ) -> anyhow::Result<(i32, HashMap<String, HashMap<Address, LiquityV2Collateral>>)> {
        let mut resolved = HashMap::new();

        if brands_and_collaterals.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut unresolved_brands_and_collaterals = HashMap::new();
        for (brand, collaterals) in brands_and_collaterals.into_iter() {
            if collaterals.is_empty() {
                unresolved_brands_and_collaterals.insert(brand, collaterals);
            } else {
                for collateral in collaterals.into_iter() {
                    if let Some(cached_collateral) =
                        self.cache.get(&(brand.clone(), collateral)).await
                    {
                        resolved
                            .entry(brand.clone())
                            .or_default()
                            .insert(collateral, cached_collateral);
                    } else {
                        unresolved_brands_and_collaterals
                            .entry(brand.clone())
                            .or_default()
                            .insert(collateral);
                    }
                }
            }
        }

        if unresolved_brands_and_collaterals.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut futures = FuturesUnordered::new();
        for client in self.liquity_v2_subgraph_clients.iter() {
            if let Some(collaterals) = unresolved_brands_and_collaterals.remove(&client.brand) {
                futures.push(
                    client
                        .fetch_collaterals(collaterals)
                        .map_ok(|collaterals| (client.brand.clone(), collaterals)),
                );
            }
        }

        let mut partially_resolved_by_brand = HashMap::new();
        while let Some(result) = futures.next().await {
            let (brand, collaterals) = result.with_context(|| {
                format!(
                    "Could not fetch collaterals from subgraph on chain with id {}",
                    self.chain_id
                )
            })?;

            partially_resolved_by_brand.insert(brand, collaterals);
        }

        let (_, resolved_prices) = prices_resolver
            .resolve(partially_resolved_by_brand.iter().fold(
                HashSet::new(),
                |mut acc, (_, collaterals)| {
                    acc.extend(collaterals.keys());
                    acc
                },
            ))
            .await
            .context("Could not find resolved prices")?;

        for (brand, partial_collaterals) in partially_resolved_by_brand.into_iter() {
            for (address, partial_collateral) in partial_collaterals.into_iter() {
                let resolved_price = *resolved_prices
                    .get(&address)
                    .with_context(|| format!("No resolved price for address {address}"))?;

                let humanized_tvl =
                    humanize_u256(partial_collateral.tvl, partial_collateral.decimals as u8)
                        .with_context(|| {
                            format!("Could not humanize TVL for collateral with address {address}")
                        })?;

                let collateral = LiquityV2Collateral {
                    decimals: partial_collateral.decimals,
                    symbol: partial_collateral.symbol,
                    name: partial_collateral.name,
                    tvl: partial_collateral.tvl.into(),
                    usd_tvl: humanized_tvl * resolved_price,
                    usd_price: resolved_price,
                    minted_debt: partial_collateral.minted_debt,
                    stability_pool_debt: partial_collateral.stability_pool_debt,
                };

                resolved
                    .entry(brand.clone())
                    .or_default()
                    .insert(address, collateral.clone());
                self.cache
                    .insert((brand.clone(), address), collateral)
                    .await;
            }
        }

        Ok((self.chain_id, resolved))
    }
}
