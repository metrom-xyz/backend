use std::{sync::Arc, time::Duration};

use anyhow::Context;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::erc4626_vault::{VaultMetadata, VaultSummary},
};
use metrom_resolver_commons::{Erc4626VaultMetadata, Erc4626VaultSummary};
use moka::future::Cache;

pub struct Erc4626VaultsResolver {
    chain_type: ChainType,
    chain_id: i32,
    data_sources: Arc<DataSourcesRegistry>,
    vaults_cache: Cache<String, Arc<Vec<Erc4626VaultSummary>>>,
    metadata_cache: Cache<(String, Address), Erc4626VaultMetadata>,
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
