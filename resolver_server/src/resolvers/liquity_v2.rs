use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    utils::humanize_u256,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_commons::LiquityV2Collateral;
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;
use metrom_commons::http::ApiError;

use metrom_chain_adapter_client::ChainAdapterClient;

use crate::resolvers::{
    coingecko::CoingeckoResolver, covalent::CovalentResolver, defillama::DefiLlamaResolver,
    prices::PricesResolver, tokens::TokensResolver,
};

// TODO: to improve caching here we could store the full list of collateral addresses
// for a brand in a cache, and then use that to fetch the cached collaterals from the
// collaterals cache. This is because in case there's no collateral address filter in
// the resolve request, we just don't look up in the cache (because the collaterals cache
// is indexed by brand and collateral address, but we don't know the full list of collateral
// addresses for a brand beforehand)

pub struct LiquityV2Resolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<(String, Address), LiquityV2Collateral>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl LiquityV2Resolver {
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

    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_collaterals(
        &self,
        brands_and_collaterals: HashMap<String, HashSet<Address>>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        covalent_resolver: &CovalentResolver,
        prices_resolver: &PricesResolver,
        tokens_resolver: &TokensResolver,
        chain_adapter_client: &ChainAdapterClient,
    ) -> Result<HashMap<String, HashMap<Address, LiquityV2Collateral>>, ApiError> {
        let mut resolved = HashMap::new();

        if brands_and_collaterals.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_brands_and_collaterals = HashMap::new();
        for (brand, collaterals) in brands_and_collaterals {
            if collaterals.is_empty() {
                unresolved_brands_and_collaterals.insert(brand, collaterals);
            } else {
                for collateral in collaterals {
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
            .liquity_v2s(self.chain_type, self.chain_id)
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
            let (brand, collaterals) = result.map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch collaterals from data source on chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause),
            })?;

            partially_resolved_by_brand.insert(brand, collaterals);
        }

        let resolved_prices = prices_resolver
            .resolve(
                partially_resolved_by_brand.iter().fold(
                    HashSet::new(),
                    |mut acc, (_, collaterals)| {
                        acc.extend(collaterals.keys());
                        acc
                    },
                ),
                coingecko_resolver,
                defillama_resolver,
                covalent_resolver,
                tokens_resolver,
                chain_adapter_client,
            )
            .await?;

        for (brand, partial_collaterals) in partially_resolved_by_brand {
            for (address, partial_collateral) in partial_collaterals {
                let resolved_price = *resolved_prices.get(&address).ok_or_else(|| ApiError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    message: format!(
                        "No resolved price for address {} in chain with type {} and id {}",
                        address, self.chain_type, self.chain_id,
                    ),
                    cause: None,
                })?;

                let humanized_tvl = humanize_u256(
                    partial_collateral.tvl,
                    partial_collateral.decimals as u8,
                )
                .map_err(|cause| ApiError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    message: format!(
                        "Could not humanize TVL for collateral with address {} in chain with type {} and id {}",
                        address, self.chain_type, self.chain_id,
                    ),
                    cause: Some(cause),
                })?;

                let collateral = LiquityV2Collateral {
                    decimals: partial_collateral.decimals,
                    symbol: partial_collateral.symbol,
                    name: partial_collateral.name,
                    tvl: partial_collateral.tvl,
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

        Ok(resolved)
    }
}
