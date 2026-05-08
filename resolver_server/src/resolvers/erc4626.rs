use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::U256;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
    utils::humanize_u256,
};
use metrom_data_sources::{
    registry::DataSourcesRegistry, traits::erc4626::Erc4626Vault as DataSourceErc4626Vault,
};
use metrom_resolver_commons::Erc4626Vault;
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;

use crate::resolvers::{
    coingecko::CoingeckoResolver, defillama::DefiLlamaResolver, prices::PricesResolver,
};

pub struct Erc4626Resolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<(String, Address), Erc4626Vault>,
    usd_tvl_cache: Cache<Address, f64>,
    all_vaults_with_usd_tvl_cache: Cache<String, HashMap<Address, Erc4626Vault>>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl Erc4626Resolver {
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
            usd_tvl_cache: Cache::builder().time_to_live(cache_ttl).build(),
            all_vaults_with_usd_tvl_cache: Cache::builder().time_to_live(cache_ttl).build(),
            data_sources,
        }
    }

    pub async fn resolve_vaults(
        &self,
        brands_and_addresses: HashMap<String, HashSet<Address>>,
        with_usd_tvl: bool,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<String, HashMap<Address, Erc4626Vault>>, ApiError> {
        let mut resolved: HashMap<String, HashMap<Address, Erc4626Vault>> = HashMap::new();

        if brands_and_addresses.is_empty() {
            return Ok(resolved);
        }

        // First pass: serve cached vault metadata, collect what's missing.
        let mut unresolved_brands_and_addresses: HashMap<String, HashSet<Address>> = HashMap::new();
        for (brand, addresses) in brands_and_addresses {
            if addresses.is_empty() {
                unresolved_brands_and_addresses.insert(brand, addresses);
            } else {
                for address in addresses {
                    if let Some(cached) = self.cache.get(&(brand.clone(), address)).await {
                        resolved
                            .entry(brand.clone())
                            .or_default()
                            .insert(address, cached);
                    } else {
                        unresolved_brands_and_addresses
                            .entry(brand.clone())
                            .or_default()
                            .insert(address);
                    }
                }
            }
        }

        // Second pass: fetch missing vault metadata. The metadata cache always
        // stores `usd_tvl: None` — TVL is hydrated separately when requested.
        if !unresolved_brands_and_addresses.is_empty() {
            let mut futures = FuturesUnordered::new();
            for (brand, data_source) in self.data_sources.erc4626s(self.chain_type, self.chain_id) {
                if let Some(addresses) = unresolved_brands_and_addresses.remove(brand) {
                    futures.push(
                        data_source
                            .fetch_vaults(addresses)
                            .map_ok(|vaults| (brand.clone(), vaults)),
                    );
                }
            }

            while let Some(result) = futures.next().await {
                let (brand, partial_vaults) = result.map_err(|cause| ApiError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    message: format!(
                        "Could not fetch ERC-4626 vaults from data source on chain with type {} and id {}",
                        self.chain_type, self.chain_id,
                    ),
                    cause: Some(cause),
                })?;

                for (address, partial_vault) in partial_vaults {
                    let vault =
                        into_resolved(&self.chain_type, self.chain_id, partial_vault, None)?;
                    self.cache
                        .insert((brand.clone(), address), vault.clone())
                        .await;
                    resolved
                        .entry(brand.clone())
                        .or_default()
                        .insert(address, vault);
                }
            }
        }

        if !with_usd_tvl {
            return Ok(resolved);
        }

        // Hydrate USD TVL: serve cached values, collect the rest for pricing.
        let mut needs_pricing: HashMap<Address, (Address, u8, U256)> = HashMap::new();
        for vaults in resolved.values_mut() {
            for vault in vaults.values_mut() {
                if let Some(cached_tvl) = self.usd_tvl_cache.get(&vault.address).await {
                    vault.usd_tvl = Some(cached_tvl);
                } else {
                    needs_pricing.insert(
                        vault.address,
                        (vault.asset, vault.asset_decimals, vault.total_assets),
                    );
                }
            }
        }

        if needs_pricing.is_empty() {
            return Ok(resolved);
        }

        let asset_addresses: HashSet<Address> =
            needs_pricing.values().map(|(asset, _, _)| *asset).collect();
        let asset_prices = prices_resolver
            .resolve(asset_addresses, coingecko_resolver, defillama_resolver)
            .await?;

        let mut tvls: HashMap<Address, f64> = HashMap::new();
        for (vault_address, (asset, asset_decimals, total_assets)) in needs_pricing {
            let asset_price = asset_prices.get(&asset).copied().unwrap_or(0.0);
            let humanized =
                humanize_u256(total_assets, asset_decimals).map_err(|cause| ApiError {
                    status: StatusCode::INTERNAL_SERVER_ERROR,
                    message: format!(
                        "Could not humanize total assets for ERC-4626 vault {vault_address} on chain with type {} and id {}",
                        self.chain_type, self.chain_id,
                    ),
                    cause: Some(cause),
                })?;
            let tvl = humanized * asset_price;
            self.usd_tvl_cache.insert(vault_address, tvl).await;
            tvls.insert(vault_address, tvl);
        }

        for vaults in resolved.values_mut() {
            for vault in vaults.values_mut() {
                if vault.usd_tvl.is_none()
                    && let Some(tvl) = tvls.get(&vault.address)
                {
                    vault.usd_tvl = Some(*tvl);
                }
            }
        }

        Ok(resolved)
    }

    pub async fn resolve_all_vaults_with_usd_tvl(
        &self,
        brand: String,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, Erc4626Vault>, ApiError> {
        if let Some(cached) = self.all_vaults_with_usd_tvl_cache.get(&brand).await {
            return Ok(cached);
        }

        let data_source = self
            .data_sources
            .try_get_erc4626_vault(self.chain_type, self.chain_id, &brand)
            .map_err(|cause| ApiError {
                status: StatusCode::BAD_REQUEST,
                message: format!(
                    "No registered ERC-4626 vault data source for brand {brand} on chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause.into()),
            })?;

        let partial_vaults = data_source
            .fetch_vaults(HashSet::new())
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch ERC-4626 vaults for brand {brand} on chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause),
            })?;

        let resolved_prices = prices_resolver
            .resolve(
                partial_vaults.values().map(|vault| vault.asset).collect(),
                coingecko_resolver,
                defillama_resolver,
            )
            .await?;

        let mut resolved: HashMap<Address, Erc4626Vault> = HashMap::new();
        for (address, partial_vault) in partial_vaults {
            let asset_price = resolved_prices.get(&partial_vault.asset).copied();
            let vault = into_resolved(&self.chain_type, self.chain_id, partial_vault, asset_price)?;
            if let Some(tvl) = vault.usd_tvl {
                self.usd_tvl_cache.insert(address, tvl).await;
            }
            self.cache
                .insert(
                    (brand.clone(), address),
                    Erc4626Vault {
                        usd_tvl: None,
                        ..vault.clone()
                    },
                )
                .await;
            resolved.insert(address, vault);
        }

        self.all_vaults_with_usd_tvl_cache
            .insert(brand, resolved.clone())
            .await;

        Ok(resolved)
    }
}

fn into_resolved(
    chain_type: &ChainType,
    chain_id: i32,
    vault: DataSourceErc4626Vault,
    asset_price: Option<f64>,
) -> Result<Erc4626Vault, ApiError> {
    let asset_decimals = u8::try_from(vault.asset_decimals).map_err(|_| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!(
            "Invalid asset decimals {} for ERC-4626 vault {} on chain with type {} and id {}",
            vault.asset_decimals, vault.address, chain_type, chain_id,
        ),
        cause: None,
    })?;

    let usd_tvl = if let Some(asset_price) = asset_price {
        let humanized =
            humanize_u256(vault.total_assets, asset_decimals).map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not humanize total assets for ERC-4626 vault {} on chain with type {} and id {}",
                    vault.address, chain_type, chain_id,
                ),
                cause: Some(cause),
            })?;
        Some(humanized * asset_price)
    } else {
        None
    };

    Ok(Erc4626Vault {
        address: vault.address,
        name: vault.name,
        symbol: vault.symbol,
        asset: vault.asset,
        asset_decimals,
        total_assets: vault.total_assets,
        usd_tvl,
    })
}
