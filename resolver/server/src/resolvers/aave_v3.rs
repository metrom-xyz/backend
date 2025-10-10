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

use crate::resolvers::{
    coingecko::CoingeckoResolver, defillama::DefiLlamaResolver, prices::PricesResolver,
};

pub struct AaveV3Resolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<(String, Address, Address), AaveV3Collateral>,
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
        brands_and_markets: HashMap<String, HashMap<Address, HashSet<Address>>>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> anyhow::Result<HashMap<String, HashMap<Address, HashMap<Address, AaveV3Collateral>>>> {
        let mut resolved: HashMap<String, HashMap<Address, HashMap<Address, AaveV3Collateral>>> =
            HashMap::new();

        if brands_and_markets.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved: HashMap<String, HashMap<Address, HashSet<Address>>> = HashMap::new();
        for (brand, markets) in brands_and_markets.into_iter() {
            for (market, collaterals) in markets.into_iter() {
                if collaterals.is_empty() {
                    unresolved
                        .entry(brand.clone())
                        .or_default()
                        .insert(market, collaterals);
                } else {
                    for collateral in collaterals.into_iter() {
                        if let Some(cached_collateral) =
                            self.cache.get(&(brand.clone(), market, collateral)).await
                        {
                            resolved
                                .entry(brand.clone())
                                .or_default()
                                .entry(market)
                                .or_default()
                                .insert(collateral, cached_collateral);
                        } else {
                            unresolved
                                .entry(brand.clone())
                                .or_default()
                                .entry(market)
                                .or_default()
                                .insert(collateral);
                        }
                    }
                }
            }
        }

        if unresolved.is_empty() {
            return Ok(resolved);
        }

        let mut futures = FuturesUnordered::new();
        for (brand, data_source) in self
            .data_sources
            .aave_v3s(self.chain_type, self.chain_id)
            .iter()
        {
            if let Some(markets) = unresolved.remove(brand) {
                for (market, collaterals) in markets {
                    futures.push(
                        data_source
                            .fetch_collaterals(market, collaterals)
                            .map_ok(move |collaterals| (brand.clone(), market, collaterals)),
                    );
                }
            }
        }

        let mut collateral_addresses = HashSet::new();
        let mut partially_resolved: HashMap<
            String,
            HashMap<
                Address,
                HashMap<Address, metrom_data_sources::traits::aave_v3::AaveV3Collateral>,
            >,
        > = HashMap::new();
        while let Some(result) = futures.next().await {
            let (brand, market, collaterals) = result.with_context(|| {
                format!(
                    "Could not fetch collaterals from data source on chain with id {}",
                    self.chain_id
                )
            })?;

            collateral_addresses.extend(collaterals.keys());
            partially_resolved
                .entry(brand)
                .or_default()
                .insert(market, collaterals);
        }

        let resolved_prices = prices_resolver
            .resolve(collateral_addresses, coingecko_resolver, defillama_resolver)
            .await
            .context("Could not find resolved prices")?;

        for (brand, markets) in partially_resolved.into_iter() {
            for (market, partial_collaterals) in markets.into_iter() {
                for (address, partial_collateral) in partial_collaterals.into_iter() {
                    let resolved_price = *resolved_prices
                        .get(&address)
                        .with_context(|| format!("No resolved price for address {address}"))?;

                    let humanized_supply = humanize_u256(
                        partial_collateral.supply,
                        partial_collateral.decimals as u8,
                    )
                    .with_context(|| {
                        format!("Could not humanize supply for collateral with address {address}")
                    })?;

                    let humanized_net_supply = humanize_u256(
                        partial_collateral.net_supply,
                        partial_collateral.decimals as u8,
                    )
                    .with_context(|| {
                        format!(
                            "Could not humanize net supply for collateral with address {address}"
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
                        net_supply: partial_collateral.net_supply,
                        usd_net_supply: humanized_net_supply * resolved_price,
                        debt: partial_collateral.debt,
                        usd_debt: humanized_debt * resolved_price,
                        usd_price: resolved_price,
                    };

                    resolved
                        .entry(brand.clone())
                        .or_default()
                        .entry(market)
                        .or_default()
                        .insert(address, collateral.clone());
                    self.cache
                        .insert((brand.clone(), market, address), collateral)
                        .await;
                }
            }
        }

        Ok(resolved)
    }
}
