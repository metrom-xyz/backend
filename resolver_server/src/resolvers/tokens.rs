use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::U256;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    types::{address::Address, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_data_sources::{humanize_u256, registry::DataSourcesRegistry};
use metrom_resolver_commons::{PricedToken, PricedTokenWithTotalSupply, Token};
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;
use warp::reject::Rejection;

use crate::resolvers::{
    coingecko::CoingeckoResolver, defillama::DefiLlamaResolver, prices::PricesResolver,
};

#[derive(Clone)]
struct CachedUsdPriceAndTotalSupply {
    usd_price: f64,
    total_supply: U256,
}

pub struct TokensResolver {
    chain_type: ChainType,
    chain_id: i32,
    usd_price_and_total_supply_cache: Cache<Address, CachedUsdPriceAndTotalSupply>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl TokensResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        cache_ttl: Duration,
        data_sources: Arc<DataSourcesRegistry>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            usd_price_and_total_supply_cache: Cache::builder().time_to_live(cache_ttl).build(),
            data_sources,
        }
    }

    pub async fn resolve_priced(
        &self,
        mut tokens: HashMap<Address, Token>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PricedToken>, Rejection> {
        let mut resolved = HashMap::new();

        let resolved_prices = prices_resolver
            .resolve(
                tokens.keys().copied().collect(),
                coingecko_resolver,
                defillama_resolver,
            )
            .await?;

        for (address, usd_price) in resolved_prices {
            let token_metadata = unwrap_or_api_error!(
                tokens.remove(&address),
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not find metadata for token with address {} in chain with type {} and id {}",
                address,
                self.chain_type,
                self.chain_id
            );

            resolved.insert(
                address,
                PricedToken {
                    decimals: token_metadata.decimals,
                    symbol: token_metadata.symbol,
                    name: token_metadata.name,
                    usd_price,
                },
            );
        }

        Ok(resolved)
    }

    pub async fn resolve_priced_with_usd_total_supply(
        &self,
        mut tokens: HashMap<Address, Token>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PricedTokenWithTotalSupply>, Rejection> {
        let mut resolved = HashMap::new();

        let addresses: Vec<Address> = tokens.keys().copied().collect();
        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_addresses = HashSet::new();
        for address in addresses.iter() {
            if let Some(cached) = self.usd_price_and_total_supply_cache.get(address).await {
                let token_metadata = unwrap_or_api_error!(
                    tokens.remove(address),
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not find metadata for token with address {} in chain with type {} and id {}",
                    address,
                    self.chain_type,
                    self.chain_id
                );

                let humanized_total_supply = unwrap_or_api_error!(
                    humanize_u256(cached.total_supply, token_metadata.decimals as u8),
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not humanize total supply for token with address {} on chain with type {} and id {}",
                    address,
                    self.chain_type,
                    self.chain_id
                );

                resolved.insert(
                    *address,
                    PricedTokenWithTotalSupply {
                        decimals: token_metadata.decimals,
                        symbol: token_metadata.symbol,
                        name: token_metadata.name,
                        usd_price: cached.usd_price,
                        total_supply: cached.total_supply,
                        usd_total_supply: humanized_total_supply * cached.usd_price,
                    },
                );
            } else {
                unresolved_addresses.insert(*address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let data_source = unwrap_or_api_error!(
            self.data_sources
                .try_get_fungible_asset(self.chain_type, self.chain_id),
            StatusCode::BAD_REQUEST,
            "No fungible asset data source for chain with type {} and id {}",
            self.chain_type,
            self.chain_id
        );

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
        for unresolved_address in unresolved_addresses.clone() {
            futures.push(
                data_source
                    .fetch_total_supply(unresolved_address)
                    .map_ok(move |supply| (unresolved_address, supply)),
            );
        }

        let mut total_supplies: HashMap<Address, U256> = HashMap::new();
        while let Some(result) = futures.next().await {
            let (address, total_supply) = unwrap_or_api_error!(
                result,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not fetch total supplies from data source"
            );
            total_supplies.insert(address, total_supply);
        }

        let resolved_prices = prices_resolver
            .resolve(unresolved_addresses, coingecko_resolver, defillama_resolver)
            .await?;

        for (address, total_supply) in total_supplies.into_iter() {
            let token_metadata = unwrap_or_api_error!(
                tokens.remove(&address),
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not find metadata for token with address {} in chain with type {} and id {}",
                address,
                self.chain_type,
                self.chain_id
            );

            let resolved_price = *unwrap_or_api_error!(
                resolved_prices.get(&address),
                StatusCode::INTERNAL_SERVER_ERROR,
                "No resolved price for address {} in chain with type {} and id {}",
                address,
                self.chain_type,
                self.chain_id
            );

            let humanized_total_supply = unwrap_or_api_error!(
                humanize_u256(total_supply, token_metadata.decimals as u8),
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not humanize total supply for token with address {} on chain with type {} and id {}",
                address,
                self.chain_type,
                self.chain_id
            );
            let usd_total_supply = humanized_total_supply * resolved_price;

            resolved.insert(
                address,
                PricedTokenWithTotalSupply {
                    decimals: token_metadata.decimals,
                    symbol: token_metadata.symbol,
                    name: token_metadata.name,
                    usd_price: resolved_price,
                    total_supply,
                    usd_total_supply,
                },
            );
            self.usd_price_and_total_supply_cache
                .insert(
                    address,
                    CachedUsdPriceAndTotalSupply {
                        usd_price: resolved_price,
                        total_supply,
                    },
                )
                .await;
        }

        Ok(resolved)
    }
}
