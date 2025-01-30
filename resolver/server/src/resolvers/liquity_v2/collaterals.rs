use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use metrom_resolver_commons::LiquityV2Collateral;
use moka::future::Cache;
use thiserror::Error;

use crate::{
    resolvers::prices::{PricesResolver, ResolvePricesError},
    subgraph::{
        convert_tvl,
        liquity_v2::{LiquityV2SubgraphClient, LiquityV2SubgraphClientError},
        ConvertTvlError,
    },
};

#[derive(Error, Debug)]
pub enum ResolveLiquityV2CollateralsError {
    #[error("Could not fetch collaterals from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] LiquityV2SubgraphClientError),
    #[error("Could not find resolved prices")]
    ResolvePrices(#[source] ResolvePricesError),
    #[error("Could not find resolved price for token with address {0}")]
    MissingPrice(Address),
    #[error("Could not humanize TVL for collateral with address {0}")]
    ConvertTvl(Address, #[source] ConvertTvlError),
}

// TODO: to improve caching here we could store the full list of collateral addresses
// for a brand in a cache, and then use that to fetch the cached collaterals from the
// collaterals cache. This is because in case there's no collateral address filter in
// the resolve request, we just don't look up in the cache (because the collaterals cache
// is indexed by brand and collateral address, but we don't know the full list of collateral
// addresses for a brand beforehand)

pub struct LiquityV2CollateralsResolver {
    chain_id: i32,
    cache: Cache<(String, Address), LiquityV2Collateral>,
    liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
}

impl LiquityV2CollateralsResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
            liquity_v2_subgraph_clients,
        })
    }

    pub async fn resolve(
        &self,
        brands_and_collaterals: HashMap<String, HashSet<Address>>,
        prices_resolver: &PricesResolver,
    ) -> Result<
        (i32, HashMap<String, HashMap<Address, LiquityV2Collateral>>),
        ResolveLiquityV2CollateralsError,
    > {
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
                futures.push(client.fetch_collaterals(collaterals));
            }
        }

        let mut partially_resolved_by_brand = HashMap::new();
        while let Some(result) = futures.next().await {
            let (brand, collaterals) = result
                .map_err(|err| ResolveLiquityV2CollateralsError::Subgraph(self.chain_id, err))?;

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
            .map_err(ResolveLiquityV2CollateralsError::ResolvePrices)?;

        let mut to_cache = HashMap::new();
        for (brand, partial_collaterals) in partially_resolved_by_brand.into_iter() {
            for (address, partial_collateral) in partial_collaterals.into_iter() {
                let resolved_price = *resolved_prices
                    .get(&address)
                    .ok_or(ResolveLiquityV2CollateralsError::MissingPrice(address))?;

                let humanized_tvl =
                    convert_tvl(partial_collateral.decimals, partial_collateral.tvl).map_err(
                        |err| ResolveLiquityV2CollateralsError::ConvertTvl(address, err),
                    )?;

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
                to_cache.insert((brand.clone(), address), collateral);
            }
        }

        Ok((self.chain_id, resolved))
    }
}
