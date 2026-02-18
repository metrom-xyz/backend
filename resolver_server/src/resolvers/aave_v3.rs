use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_data_sources::{
    humanize_u256, registry::DataSourcesRegistry, traits::aave_v3::AaaveV3NetPosition,
};
use metrom_resolver_commons::{AaveV3Collateral, AaveV3UsdNetSupplySelector};
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;
use warp::reject::Rejection;

use crate::resolvers::{
    coingecko::CoingeckoResolver, defillama::DefiLlamaResolver, prices::PricesResolver,
};

pub struct AaveV3Resolver {
    chain_type: ChainType,
    chain_id: i32,
    collaterals_cache: Cache<(String, Address, Address), AaveV3Collateral>,
    usd_net_supply_cache: Cache<(String, Address, AaveV3UsdNetSupplySelector), f64>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl AaveV3Resolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        collaterals_cache_ttl: Duration,
        usd_net_supply_cache_ttl: Duration,
        data_sources: Arc<DataSourcesRegistry>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            collaterals_cache: Cache::builder().time_to_live(collaterals_cache_ttl).build(),
            usd_net_supply_cache: Cache::builder()
                .time_to_live(usd_net_supply_cache_ttl)
                .build(),
            data_sources,
        }
    }

    pub async fn resolve_collaterals(
        &self,
        brands_and_markets: HashMap<String, HashMap<Address, HashSet<Address>>>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<String, HashMap<Address, HashMap<Address, AaveV3Collateral>>>, Rejection>
    {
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
                        if let Some(cached_collateral) = self
                            .collaterals_cache
                            .get(&(brand.clone(), market, collateral))
                            .await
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
        for (brand, data_source) in self.data_sources.aave_v3s(self.chain_type, self.chain_id) {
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
            let (brand, market, collaterals) = unwrap_or_api_error!(
                result,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not fetch collaterals from data source on chain with id {}",
                self.chain_id
            );

            collateral_addresses.extend(collaterals.keys());
            partially_resolved
                .entry(brand)
                .or_default()
                .insert(market, collaterals);
        }

        let resolved_prices = prices_resolver
            .resolve(collateral_addresses, coingecko_resolver, defillama_resolver)
            .await?;

        for (brand, markets) in partially_resolved.into_iter() {
            for (market, partial_collaterals) in markets.into_iter() {
                for (address, partial_collateral) in partial_collaterals.into_iter() {
                    let resolved_price = *unwrap_or_api_error!(
                        resolved_prices.get(&address),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "No resolved price for address {address}"
                    );

                    let humanized_supply = unwrap_or_api_error!(
                        humanize_u256(partial_collateral.supply, partial_collateral.decimals as u8,),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not humanize supply for collateral with address {} in chain with type {} and id {}",
                        address,
                        self.chain_type,
                        self.chain_id
                    );

                    let humanized_debt = unwrap_or_api_error!(
                        humanize_u256(partial_collateral.debt, partial_collateral.decimals as u8,),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not humanize debt for collateral with address {} in chain with type {} and id {}",
                        address,
                        self.chain_type,
                        self.chain_id
                    );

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
                        .entry(market)
                        .or_default()
                        .insert(address, collateral.clone());
                    self.collaterals_cache
                        .insert((brand.clone(), market, address), collateral)
                        .await;
                }
            }
        }

        Ok(resolved)
    }

    pub async fn resolve_usd_net_supplies(
        &self,
        selector: HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<
        HashMap<String, HashMap<Address, HashMap<AaveV3UsdNetSupplySelector, f64>>>,
        Rejection,
    > {
        let mut resolved: HashMap<
            String,
            HashMap<Address, HashMap<AaveV3UsdNetSupplySelector, f64>>,
        > = HashMap::new();

        if selector.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved: HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>> =
            HashMap::new();
        for (brand, markets) in selector {
            for (market, selectors) in markets {
                if !selectors.is_empty() {
                    for filter in selectors {
                        if let Some(cached_usd_net_supply) = self
                            .usd_net_supply_cache
                            .get(&(brand.clone(), market, filter.clone()))
                            .await
                        {
                            resolved
                                .entry(brand.clone())
                                .or_default()
                                .entry(market)
                                .or_default()
                                .insert(filter, cached_usd_net_supply);
                        } else {
                            unresolved
                                .entry(brand.clone())
                                .or_default()
                                .entry(market)
                                .or_default()
                                .insert(filter);
                        }
                    }
                }
            }
        }

        if unresolved.is_empty() {
            return Ok(resolved);
        }

        let mut futures = FuturesUnordered::new();
        for (brand, data_source) in self.data_sources.aave_v3s(self.chain_type, self.chain_id) {
            if let Some(markets) = unresolved.remove(brand) {
                for (market, filters) in markets {
                    for filter in filters {
                        futures.push(
                            data_source
                                .fetch_net_positions(
                                    market,
                                    filter.address,
                                    filter
                                        .blacklisted_cross_borrow_collaterals
                                        .clone()
                                        .into_iter()
                                        .collect(),
                                )
                                .map_ok(move |net_positions| {
                                    (brand.clone(), market, filter, net_positions)
                                }),
                        );
                    }
                }
            }
        }

        let mut collateral_addresses = HashSet::new();
        #[allow(clippy::type_complexity)]
        let mut partially_resolved: HashMap<
            String,
            HashMap<
                Address,
                HashMap<AaveV3UsdNetSupplySelector, HashMap<Address, AaaveV3NetPosition>>,
            >,
        > = HashMap::new();
        while let Some(result) = futures.next().await {
            let (brand, market, filter, net_positions) = unwrap_or_api_error!(
                result,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not fetch net positions from data source on chain with id {}",
                self.chain_id
            );

            collateral_addresses.insert(filter.address);
            collateral_addresses.extend(filter.blacklisted_cross_borrow_collaterals.clone());

            partially_resolved
                .entry(brand)
                .or_default()
                .entry(market)
                .or_default()
                .insert(filter, net_positions);
        }

        let resolved_prices = prices_resolver
            .resolve(collateral_addresses, coingecko_resolver, defillama_resolver)
            .await?;

        for (brand, markets) in partially_resolved {
            for (market, selector) in markets {
                for (filter, net_positions) in selector {
                    let mut usd_net_supply = 0.0;

                    let resolved_targeted_collateral_price = *unwrap_or_api_error!(
                        resolved_prices.get(&filter.address),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "No resolved price for targeted collateral {}",
                        filter.address
                    );

                    for (_, net_position) in net_positions {
                        // extra safety check, we ignore all accounts that have no supply
                        if net_position.supply == 0.0 {
                            continue;
                        }

                        usd_net_supply += net_position.supply * resolved_targeted_collateral_price;

                        for (token_address, debt) in net_position.debts {
                            let resolved_price = *unwrap_or_api_error!(
                                resolved_prices.get(&token_address),
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "No resolved price for address {token_address}"
                            );
                            usd_net_supply -= debt * resolved_price;
                        }
                    }

                    let usd_net_supply = usd_net_supply.max(0.0);

                    resolved
                        .entry(brand.clone())
                        .or_default()
                        .entry(market)
                        .or_default()
                        .insert(filter.clone(), usd_net_supply);
                    self.usd_net_supply_cache
                        .insert((brand.clone(), market, filter), usd_net_supply)
                        .await;
                }
            }
        }

        Ok(resolved)
    }
}
