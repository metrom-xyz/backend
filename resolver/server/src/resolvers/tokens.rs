use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::{U256, address, b256};
use anyhow::Context;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::types::{
    address::{Address, B256Address},
    chain_type::ChainType,
};
use metrom_data_sources::{humanize_u256, registry::DataSourcesRegistry};
use metrom_resolver_commons::{PricedToken, PricedTokenWithTvl, Token};
use moka::future::Cache;

use crate::resolvers::{coingecko::CoingeckoResolver, prices::PricesResolver};

pub static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 4] = [
    Address::B160(address!("0000000000000000000000000000000000000000")),
    Address::B160(address!("000000000000000000000000000000000000dead")),
    Address::B256(B256Address(b256!(
        "0000000000000000000000000000000000000000000000000000000000000000"
    ))),
    Address::B256(B256Address(b256!(
        "000000000000000000000000000000000000000000000000000000000000dead"
    ))),
];

#[derive(Clone)]
struct CachedUsdPriceAndTvl {
    usd_price: f64,
    usd_tvl: f64,
}

pub struct TokensResolver {
    chain_type: ChainType,
    chain_id: i32,
    usd_price_and_tvl_cache: Cache<Address, CachedUsdPriceAndTvl>,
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
            usd_price_and_tvl_cache: Cache::builder().time_to_live(cache_ttl).build(),
            data_sources,
        }
    }

    pub async fn resolve_priced(
        &self,
        mut tokens: HashMap<Address, Token>,
        coingecko_resolver: &CoingeckoResolver,
        prices_resolver: &PricesResolver,
    ) -> anyhow::Result<HashMap<Address, PricedToken>> {
        let mut resolved = HashMap::new();

        let resolved_prices = prices_resolver
            .resolve(tokens.keys().copied().collect(), coingecko_resolver)
            .await
            .context("Could not resolve prices")?;

        for (address, usd_price) in resolved_prices.into_iter() {
            let token_metadata = tokens.remove(&address).with_context(|| format!("Could not find metadata for token with address {} in chain with type {} and id {}", address, self.chain_type, self.chain_id))?;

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

    pub async fn resolve_priced_with_usd_tvl(
        &self,
        mut tokens: HashMap<Address, Token>,
        coingecko_resolver: &CoingeckoResolver,
        prices_resolver: &PricesResolver,
    ) -> anyhow::Result<HashMap<Address, PricedTokenWithTvl>> {
        let mut resolved = HashMap::new();

        let addresses: Vec<Address> = tokens.keys().copied().collect();
        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_addresses = HashSet::new();
        for address in addresses.iter() {
            if let Some(cached) = self.usd_price_and_tvl_cache.get(address).await {
                let token_metadata = tokens.remove(&address).with_context(|| format!("Could not find metadata for token with address {} in chain with type {} and id {}", address, self.chain_type, self.chain_id))?;

                resolved.insert(
                    *address,
                    PricedTokenWithTvl {
                        decimals: token_metadata.decimals,
                        symbol: token_metadata.symbol,
                        name: token_metadata.name,
                        usd_price: cached.usd_price,
                        usd_tvl: cached.usd_tvl,
                    },
                );
            } else {
                unresolved_addresses.insert(*address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let unresolved_addresses: Vec<Address> = unresolved_addresses.into_iter().collect();

        let data_source = self
            .data_sources
            .try_get_fungible_asset(self.chain_type, self.chain_id)
            .with_context(|| {
                format!(
                    "No fungible asset data source for chain with type {} and id {}",
                    self.chain_type, self.chain_id
                )
            })?;

        let mut futures = FuturesUnordered::<_>::new();
        for address in unresolved_addresses.clone() {
            futures.push(
                data_source
                    .fetch_current_positions(vec![address])
                    .map_ok(move |positions| (address, positions)),
            );
        }

        let mut humanized_tvls = HashMap::new();
        while let Some(result) = futures.next().await {
            let (address, positions) = result.with_context(|| {
                format!(
                    "Could not fetch collaterals from data source on chain with id {}",
                    self.chain_id
                )
            })?;

            let token_decimals = tokens.get(&address).map(|token| token.decimals).with_context(|| format!("Could not find decimals for token with address {} in chain with type {} and id {}", address, self.chain_type, self.chain_id))?;

            let tvl = positions.into_iter().fold(U256::ZERO, |acc, pos| {
                if DEFAULT_BLACKLISTED_ADDRESSES.contains(&pos.owner) {
                    acc
                } else {
                    acc + pos.virtual_weight()
                }
            });

            humanized_tvls.insert(
                address,
                humanize_u256(tvl, token_decimals as u8).context("Could not humanize TVL")?,
            );
        }

        let resolved_prices = prices_resolver
            .resolve(
                unresolved_addresses.into_iter().collect(),
                coingecko_resolver,
            )
            .await
            .context("Could not resolve prices")?;

        for (address, tvl) in humanized_tvls.into_iter() {
            let token_metadata = tokens.remove(&address).with_context(|| format!("Could not find metadata for token with address {} in chain with type {} and id {}", address, self.chain_type, self.chain_id))?;

            let resolved_price = *resolved_prices.get(&address).with_context(|| {
                format!(
                    "No resolved price for address {} in chain with type {} and id {}",
                    address, self.chain_type, self.chain_id
                )
            })?;

            resolved.insert(
                address,
                PricedTokenWithTvl {
                    decimals: token_metadata.decimals,
                    symbol: token_metadata.symbol,
                    name: token_metadata.name,
                    usd_price: resolved_price,
                    usd_tvl: tvl * resolved_price,
                },
            );
            self.usd_price_and_tvl_cache
                .insert(
                    address,
                    CachedUsdPriceAndTvl {
                        usd_price: resolved_price,
                        usd_tvl: tvl,
                    },
                )
                .await;
        }

        Ok(resolved)
    }
}
