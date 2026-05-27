use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::B256;
use anyhow::Context;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use moka::future::Cache;

pub struct MetromResolver {
    chain_type: ChainType,
    chain_id: i32,
    data_sources: Arc<DataSourcesRegistry>,
    campaign_ids_by_owner_cache: Cache<Address, Arc<Vec<B256>>>,
}

impl MetromResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        data_sources: Arc<DataSourcesRegistry>,
        cache_ttl: Duration,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            data_sources,
            campaign_ids_by_owner_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
        }
    }

    pub async fn resolve_campaign_ids_by_owners(
        &self,
        owners: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, Arc<Vec<B256>>>> {
        if owners.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<Address, Arc<Vec<B256>>> = HashMap::with_capacity(owners.len());
        let mut missing: Vec<Address> = Vec::new();
        for owner in owners {
            if let Some(cached) = self.campaign_ids_by_owner_cache.get(&owner).await {
                resolved.insert(owner, cached);
            } else {
                missing.push(owner);
            }
        }

        if missing.is_empty() {
            return Ok(resolved);
        }

        let data_source = self
            .data_sources
            .try_get_metrom(self.chain_type, self.chain_id)
            .with_context(|| {
                format!(
                    "No metrom data source for chain with type {} and id {}",
                    self.chain_type, self.chain_id
                )
            })?;

        let mut futures: FuturesUnordered<_> = missing
            .into_iter()
            .map(|owner| {
                data_source
                    .fetch_campaign_ids_by_owners(vec![owner])
                    .map_ok(move |ids| (owner, ids))
            })
            .collect();

        while let Some(result) = futures.next().await {
            let (owner, ids) = result
                .with_context(|| "Could not fetch campaign ids for an owner from the subgraph")?;
            let entry = Arc::new(ids);
            self.campaign_ids_by_owner_cache
                .insert(owner, entry.clone())
                .await;
            resolved.insert(owner, entry);
        }

        Ok(resolved)
    }
}
