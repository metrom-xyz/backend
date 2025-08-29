use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::{humanize_u256, registry::DataSourcesRegistry};
use metrom_resolver_commons::AaveV3Collateral;
use moka::future::Cache;

use crate::resolvers::prices::PricesResolver;

pub struct AaveV3Resolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<(String, Address), AaveV3Collateral>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl AaveV3Resolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        cache_ttl: Duration,
        data_sources: Arc<DataSourcesRegistry>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
            data_sources,
        }
    }

    pub async fn resolve_collaterals(
        &self,
        brands_and_collaterals: HashMap<String, HashSet<Address>>,
        prices_resolver: &PricesResolver,
    ) -> anyhow::Result<HashMap<String, HashMap<Address, AaveV3Collateral>>> {
        let mut resolved = HashMap::new();

        if brands_and_collaterals.is_empty() {
            return Ok(resolved);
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
            return Ok(resolved);
        }

        let mut futures = FuturesUnordered::new();
        for (brand, data_source) in self
            .data_sources
            .aave_v3s(self.chain_type, self.chain_id)
            .iter()
        {
            if let Some(collaterals) = unresolved_brands_and_collaterals.remove(brand) {
                futures.push(
                    data_source
                        .fetch_collaterals(collaterals)
                        .map_ok(|collaterals| (brand.clone(), collaterals)),
                );
            }
        }

        let mut partially_resolved_by_brand = HashMap::new();
        while let Some(result) = futures.next().await {
            let (brand, collaterals) = result.with_context(|| {
                format!(
                    "Could not fetch collaterals from data source on chain with id {}",
                    self.chain_id
                )
            })?;

            partially_resolved_by_brand.insert(brand, collaterals);
        }

        let resolved_prices = prices_resolver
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

                let humanized_supply =
                    humanize_u256(partial_collateral.supply, partial_collateral.decimals as u8)
                        .with_context(|| {
                            format!(
                                "Could not humanize supply for collateral with address {address}"
                            )
                        })?;

                let humanized_debt =
                    humanize_u256(partial_collateral.debt, partial_collateral.decimals as u8)
                        .with_context(|| {
                            format!("Could not humanize debt for collateral with address {address}")
                        })?;

                let collateral = AaveV3Collateral {
                    decimals: partial_collateral.decimals,
                    symbol: partial_collateral.symbol,
                    name: partial_collateral.name,
                    supply: partial_collateral.supply,
                    usd_supply: humanized_supply * resolved_price,
                    debt: partial_collateral.debt,
                    usd_debt: humanized_debt * resolved_price,
                    usd_price: resolved_price,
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

        Ok(resolved)
    }
}
