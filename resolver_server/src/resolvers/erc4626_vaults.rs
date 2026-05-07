use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::erc4626_vault::{VaultMetadata, VaultSummary},
};
use metrom_resolver_commons::{Erc4626VaultMetadata, Erc4626VaultSummary};
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;
use metrom_commons::http::ApiError;

pub struct Erc4626VaultsResolver {
    chain_type: ChainType,
    chain_id: i32,
    data_sources: Arc<DataSourcesRegistry>,
    vaults_cache: Cache<String, Arc<Vec<Erc4626VaultSummary>>>,
    metadata_cache: Cache<(String, Address), Erc4626VaultMetadata>,
    usd_tvl_cache: Cache<Address, f64>,
}

impl Erc4626VaultsResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        cache_ttl: Duration,
        data_sources: Arc<DataSourcesRegistry>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            data_sources,
            vaults_cache: Cache::builder().time_to_live(cache_ttl).build(),
            metadata_cache: Cache::builder().time_to_live(cache_ttl).build(),
            usd_tvl_cache: Cache::builder().time_to_live(cache_ttl).build(),
        }
    }

    pub fn resolve_brands(&self) -> Vec<String> {
        self.data_sources
            .erc4626_vaults(self.chain_type, self.chain_id)
            .map(|(brand, _)| brand.clone())
            .collect()
    }

    pub async fn resolve_vaults(
        &self,
        brand: String,
    ) -> anyhow::Result<Arc<Vec<Erc4626VaultSummary>>> {
        if let Some(cached) = self.vaults_cache.get(&brand).await {
            return Ok(cached);
        }

        let data_source = self
            .data_sources
            .try_get_erc4626_vault(self.chain_type, self.chain_id, &brand)
            .with_context(|| {
                format!(
                    "No registered ERC-4626 vault data source for brand {brand} on chain with type {} and id {}",
                    self.chain_type, self.chain_id
                )
            })?;

        let summaries: Vec<Erc4626VaultSummary> = data_source
            .list_vaults()
            .await
            .with_context(|| {
                format!(
                    "Could not list vaults for brand {brand} on chain with type {} and id {}",
                    self.chain_type, self.chain_id
                )
            })?
            .into_iter()
            .map(into_summary)
            .collect();
        let summaries = Arc::new(summaries);

        self.vaults_cache.insert(brand, summaries.clone()).await;

        Ok(summaries)
    }

    pub async fn resolve_vault(
        &self,
        brand: String,
        vault: Address,
    ) -> anyhow::Result<Erc4626VaultMetadata> {
        let key = (brand, vault);
        if let Some(cached) = self.metadata_cache.get(&key).await {
            return Ok(cached);
        }

        let data_source = self
            .data_sources
            .try_get_erc4626_vault(self.chain_type, self.chain_id, &key.0)
            .with_context(|| {
                format!(
                    "No registered ERC-4626 vault data source for brand {} on chain with type {} and id {}",
                    key.0, self.chain_type, self.chain_id
                )
            })?;

        let metadata = into_metadata(
            data_source
                .fetch_vault(vault, None)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch ERC-4626 vault {vault} metadata for brand {} on chain with type {} and id {}",
                        key.0, self.chain_type, self.chain_id
                    )
                })?,
        );

        self.metadata_cache.insert(key, metadata.clone()).await;

        Ok(metadata)
    }

    pub async fn resolve_vault_usd_tvls(
        &self,
        selector: HashMap<String, HashSet<Address>>,
    ) -> Result<HashMap<Address, f64>, ApiError> {
        let mut resolved: HashMap<Address, f64> = HashMap::new();

        if selector.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved: HashMap<String, HashSet<Address>> = HashMap::new();
        for (brand, vaults) in selector {
            for vault in vaults {
                if let Some(cached) = self.usd_tvl_cache.get(&vault).await {
                    resolved.insert(vault, cached);
                } else {
                    unresolved
                        .entry(brand.clone())
                        .or_default()
                        .insert(vault);
                }
            }
        }

        if unresolved.is_empty() {
            return Ok(resolved);
        }

        let mut futures = FuturesUnordered::new();
        for (brand, data_source) in self
            .data_sources
            .erc4626_vaults(self.chain_type, self.chain_id)
        {
            if let Some(vaults) = unresolved.remove(brand) {
                for vault in vaults {
                    futures.push(
                        data_source
                            .fetch_vault_usd_value(vault, None)
                            .map_ok(move |usd_tvl| (vault, usd_tvl)),
                    );
                }
            }
        }

        while let Some(result) = futures.next().await {
            let (vault, usd_tvl) = result.map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch USD TVL for ERC-4626 vault on chain with type {} and id {}",
                    self.chain_type, self.chain_id,
                ),
                cause: Some(cause),
            })?;

            resolved.insert(vault, usd_tvl);
            self.usd_tvl_cache.insert(vault, usd_tvl).await;
        }

        Ok(resolved)
    }
}

fn into_summary(v: VaultSummary) -> Erc4626VaultSummary {
    Erc4626VaultSummary {
        address: v.address,
        name: v.name,
        symbol: v.symbol,
        underlying: v.underlying,
    }
}

fn into_metadata(v: VaultMetadata) -> Erc4626VaultMetadata {
    Erc4626VaultMetadata {
        address: v.address,
        underlying: v.underlying,
        underlying_decimals: v.underlying_decimals,
        share_decimals: v.share_decimals,
        total_assets: v.total_assets,
        total_supply: v.total_supply,
        price_per_share: v.price_per_share,
    }
}
