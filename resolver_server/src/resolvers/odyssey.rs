use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    types::{address::Address, chain_type::ChainType, serde::SerdeNativeI32},
    unwrap_or_api_error,
    utils::humanize_u256,
};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::odyssey::OdysseyStrategyAsset as DataSourceOdysseyStrategyAsset,
};
use metrom_resolver_commons::OdysseyStrategyAsset;
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;
use warp::reject::Rejection;

use crate::resolvers::{
    coingecko::CoingeckoResolver, defillama::DefiLlamaResolver, prices::PricesResolver,
};

pub struct OdysseyResolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<(String, i32, Address), OdysseyStrategyAsset>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl OdysseyResolver {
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

    pub async fn resolve_strategy_assets(
        &self,
        strategy_assets: HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<
        HashMap<String, HashMap<SerdeNativeI32, HashMap<Address, OdysseyStrategyAsset>>>,
        Rejection,
    > {
        let mut resolved = HashMap::new();

        if strategy_assets.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_strategy_assets: HashMap<
            String,
            HashMap<SerdeNativeI32, HashSet<Address>>,
        > = HashMap::new();
        for (brand, strategies) in strategy_assets {
            for (id, assets) in strategies {
                if assets.is_empty() {
                    unresolved_strategy_assets
                        .entry(brand.clone())
                        .or_default()
                        .entry(id)
                        .or_default()
                        .extend(assets);
                } else {
                    for asset in assets {
                        if let Some(cached_asset) =
                            self.cache.get(&(brand.clone(), id.0, asset)).await
                        {
                            resolved
                                .entry(brand.clone())
                                .or_default()
                                .entry(id)
                                .or_default()
                                .insert(asset, cached_asset);
                        } else {
                            unresolved_strategy_assets
                                .entry(brand.clone())
                                .or_default()
                                .entry(id)
                                .or_default()
                                .insert(asset);
                        }
                    }
                }
            }
        }

        if unresolved_strategy_assets.is_empty() {
            return Ok(resolved);
        }

        let mut futures = FuturesUnordered::new();
        for (brand, data_source) in self.data_sources.odysseys(self.chain_type, self.chain_id) {
            if let Some(strategies) = unresolved_strategy_assets.remove(brand) {
                for (id, assets) in strategies {
                    futures.push(
                        data_source
                            .fetch_strategy_assets(id.0, assets)
                            .map_ok(move |out| (brand.clone(), id, out)),
                    );
                }
            }
        }

        let mut asset_addresses = HashSet::new();
        let mut partially_resolved: HashMap<
            String,
            HashMap<SerdeNativeI32, HashMap<Address, DataSourceOdysseyStrategyAsset>>,
        > = HashMap::new();
        while let Some(result) = futures.next().await {
            let (brand, strategy_id, assets) = unwrap_or_api_error!(
                result,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not fetch collaterals from data source on chain with type {} and id {}",
                self.chain_type,
                self.chain_id
            );

            asset_addresses.extend(assets.keys().copied());

            partially_resolved
                .entry(brand)
                .or_default()
                .insert(strategy_id, assets);
        }

        let resolved_prices = prices_resolver
            .resolve(asset_addresses, coingecko_resolver, defillama_resolver)
            .await?;

        for (brand, strategies) in partially_resolved {
            for (strategy_id, partial_assets) in strategies {
                for (address, partial_asset) in partial_assets {
                    let resolved_price = *unwrap_or_api_error!(
                        resolved_prices.get(&address),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "No resolved price for address {} in chain with type {} and id {}",
                        address,
                        self.chain_type,
                        self.chain_id
                    );

                    let humanized_deposited = unwrap_or_api_error!(
                        humanize_u256(partial_asset.total_deposited, partial_asset.decimals as u8),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not humanize total deposited for asset with address {} in chain with type {} and id {}",
                        address,
                        self.chain_type,
                        self.chain_id
                    );

                    let humanized_allocated = unwrap_or_api_error!(
                        humanize_u256(partial_asset.total_allocated, partial_asset.decimals as u8),
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not humanize total allocated for asset with address {} in chain with type {} and id {}",
                        address,
                        self.chain_type,
                        self.chain_id
                    );

                    let asset = OdysseyStrategyAsset {
                        decimals: partial_asset.decimals,
                        symbol: partial_asset.symbol,
                        name: partial_asset.name,
                        total_allocated: partial_asset.total_allocated,
                        usd_total_deposited: humanized_deposited * resolved_price,
                        usd_price: resolved_price,
                        usd_total_allocated: humanized_allocated * resolved_price,
                        total_deposited: partial_asset.total_deposited,
                    };

                    resolved
                        .entry(brand.clone())
                        .or_default()
                        .entry(strategy_id)
                        .or_default()
                        .insert(address, asset.clone());

                    self.cache
                        .insert((brand.clone(), strategy_id.0, address), asset)
                        .await;
                }
            }
        }

        Ok(resolved)
    }
}
