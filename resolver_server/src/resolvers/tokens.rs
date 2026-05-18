use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use alloy::primitives::U256;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
    utils::humanize_u256,
};
use metrom_resolver_commons::{PricedToken, PricedTokenWithTotalSupply, Token};
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;

use crate::resolvers::{
    coingecko::CoingeckoResolver, covalent::CovalentResolver, defillama::DefiLlamaResolver,
    prices::PricesResolver,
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
    tokens_cache: Cache<Address, Token>,
}

impl TokensResolver {
    pub fn new(chain_type: ChainType, chain_id: i32, cache_ttl: Duration) -> Self {
        Self {
            chain_type,
            chain_id,
            usd_price_and_total_supply_cache: Cache::builder().time_to_live(cache_ttl).build(),
            tokens_cache: Cache::builder().time_to_live(cache_ttl).build(),
        }
    }

    pub async fn resolve_unpriced(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
    ) -> Result<HashMap<Address, Token>, ApiError> {
        let mut resolved = HashMap::new();

        let mut unresolved_addresses = HashSet::new();
        for address in addresses {
            if let Some(cached) = self.tokens_cache.get(&address).await {
                resolved.insert(address, cached);
            } else {
                unresolved_addresses.insert(address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let tokens = chain_adapter_client
            .fetch_tokens_metadata(unresolved_addresses)
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch tokens metadadta from chain adapter client for chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause.into()),
            })?;

        for (address, token) in tokens {
            resolved.insert(address, token.clone());
            self.tokens_cache.insert(address, token).await;
        }

        Ok(resolved)
    }

    pub async fn resolve_priced(
        &self,
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        covalent_resolver: &CovalentResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PricedToken>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut resolved_unpriced = self
            .resolve_unpriced(addresses.clone(), chain_adapter_client)
            .await?;

        let resolved_prices = prices_resolver
            .resolve(
                addresses,
                coingecko_resolver,
                defillama_resolver,
                covalent_resolver,
            )
            .await?;

        for (address, usd_price) in resolved_prices {
            let token_metadata = resolved_unpriced.remove(&address).ok_or_else(|| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not find metadata for token with address {} in chain with type {} and id {}",
                    address, self.chain_type, self.chain_id,
                ),
                cause: None,
            })?;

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
        addresses: HashSet<Address>,
        chain_adapter_client: &ChainAdapterClient,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        covalent_resolver: &CovalentResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PricedTokenWithTotalSupply>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut resolved_unpriced = self
            .resolve_unpriced(addresses.clone(), chain_adapter_client)
            .await?;

        let mut unresolved_addresses = HashSet::new();
        for address in &addresses {
            if let Some(cached) = self.usd_price_and_total_supply_cache.get(address).await {
                let token_metadata = match resolved_unpriced.get(address) {
                    Some(value) => value,
                    None => {
                        tracing::warn!(
                            "Could not find metadata for token with address {address} on chain with type {} and id {}, skipping",
                            self.chain_type,
                            self.chain_id,
                        );
                        continue;
                    }
                };

                resolved.insert(
                    *address,
                    self.build_priced(
                        *address,
                        token_metadata.decimals,
                        token_metadata.symbol.clone(),
                        token_metadata.name.clone(),
                        cached.usd_price,
                        cached.total_supply,
                    )?,
                );
            } else {
                unresolved_addresses.insert(*address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let circulating_supplies = chain_adapter_client
            .fetch_circulating_supplies(unresolved_addresses.clone())
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch circulating supplies from chain adapter for chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause.into()),
            })?;

        let resolved_prices = prices_resolver
            .resolve(
                unresolved_addresses.clone(),
                coingecko_resolver,
                defillama_resolver,
                covalent_resolver,
            )
            .await?;

        for address in unresolved_addresses {
            let total_supply = match circulating_supplies.get(&address).copied() {
                Some(value) => value,
                None => {
                    tracing::warn!(
                        "No circulating supply returned for token with address {address} on chain with type {} and id {}, skipping",
                        self.chain_type,
                        self.chain_id,
                    );
                    continue;
                }
            };
            let usd_price = match resolved_prices.get(&address).copied() {
                Some(value) => value,
                None => {
                    tracing::warn!(
                        "No resolved price for address {address} on chain with type {} and id {}, skipping",
                        self.chain_type,
                        self.chain_id,
                    );
                    continue;
                }
            };
            let token_metadata = match resolved_unpriced.remove(&address) {
                Some(value) => value,
                None => {
                    tracing::warn!(
                        "Could not find metadata for token with address {address} on chain with type {} and id {}, skipping",
                        self.chain_type,
                        self.chain_id,
                    );
                    continue;
                }
            };

            resolved.insert(
                address,
                self.build_priced(
                    address,
                    token_metadata.decimals,
                    token_metadata.symbol,
                    token_metadata.name,
                    usd_price,
                    total_supply,
                )?,
            );
            self.usd_price_and_total_supply_cache
                .insert(
                    address,
                    CachedUsdPriceAndTotalSupply {
                        usd_price,
                        total_supply,
                    },
                )
                .await;
        }

        Ok(resolved)
    }

    fn build_priced(
        &self,
        address: Address,
        decimals: i32,
        symbol: String,
        name: String,
        usd_price: f64,
        total_supply: U256,
    ) -> Result<PricedTokenWithTotalSupply, ApiError> {
        let humanized = humanize_u256(total_supply, decimals as u8).map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not humanize total supply for token with address {address} on chain with type {} and id {}",
                self.chain_type, self.chain_id,
            ),
            cause: Some(cause),
        })?;
        let usd_total_supply = humanized * usd_price;
        Ok(PricedTokenWithTotalSupply {
            decimals,
            symbol,
            name,
            usd_price,
            total_supply,
            usd_total_supply,
        })
    }
}
