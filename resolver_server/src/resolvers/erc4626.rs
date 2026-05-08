use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::{
    http::ApiError,
    types::{address::Address, chain_type::ChainType},
};
use metrom_data_sources::{
    registry::DataSourcesRegistry, traits::erc4626::Erc4626Vault as DataSourceErc4626Vault,
};
use metrom_resolver_commons::Erc4626Vault;
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;

pub struct Erc4626Resolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<(String, Address), Erc4626Vault>,
    all_vaults_cache: Cache<String, HashMap<Address, Erc4626Vault>>,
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
            all_vaults_cache: Cache::builder().time_to_live(cache_ttl).build(),
            data_sources,
        }
    }

    pub async fn resolve_vaults(
        &self,
        brands_and_addresses: HashMap<String, HashSet<Address>>,
    ) -> Result<HashMap<String, HashMap<Address, Erc4626Vault>>, ApiError> {
        let mut resolved: HashMap<String, HashMap<Address, Erc4626Vault>> = HashMap::new();

        if brands_and_addresses.is_empty() {
            return Ok(resolved);
        }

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

        if unresolved_brands_and_addresses.is_empty() {
            return Ok(resolved);
        }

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
                let vault = into_resolved(&self.chain_type, self.chain_id, partial_vault)?;
                self.cache
                    .insert((brand.clone(), address), vault.clone())
                    .await;
                resolved
                    .entry(brand.clone())
                    .or_default()
                    .insert(address, vault);
            }
        }

        Ok(resolved)
    }

    pub async fn resolve_all_vaults_with_usd_tvl(
        &self,
        brand: String,
    ) -> Result<HashMap<Address, Erc4626Vault>, ApiError> {
        if let Some(cached) = self.all_vaults_cache.get(&brand).await {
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

        let mut resolved: HashMap<Address, Erc4626Vault> = HashMap::new();
        for (address, partial_vault) in partial_vaults {
            let vault = into_resolved(&self.chain_type, self.chain_id, partial_vault)?;
            self.cache
                .insert((brand.clone(), address), vault.clone())
                .await;
            resolved.insert(address, vault);
        }

        self.all_vaults_cache.insert(brand, resolved.clone()).await;

        Ok(resolved)
    }
}

fn into_resolved(
    chain_type: &ChainType,
    chain_id: i32,
    vault: DataSourceErc4626Vault,
) -> Result<Erc4626Vault, ApiError> {
    let asset_decimals = u8::try_from(vault.asset_decimals).map_err(|_| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: format!(
            "Invalid asset decimals {} for ERC-4626 vault {} on chain with type {} and id {}",
            vault.asset_decimals, vault.address, chain_type, chain_id,
        ),
        cause: None,
    })?;

    Ok(Erc4626Vault {
        address: vault.address,
        name: vault.name,
        symbol: vault.symbol,
        asset: vault.asset,
        asset_decimals,
        total_assets: vault.total_assets,
        usd_tvl: vault.usd_tvl,
    })
}
