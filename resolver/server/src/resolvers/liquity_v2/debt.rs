use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::primitives::map::HashSet;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use moka::future::Cache;

use crate::subgraph::liquity_v2::{LiquityV2SubgraphClient, LiquityV2SubgraphClientError};

pub struct LiquityV2DebtResolver {
    chain_id: i32,
    cache: Cache<String, f64>,
    liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
}

impl LiquityV2DebtResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
            liquity_v2_subgraph_clients,
        })
    }

    pub async fn resolve(
        &self,
        brands: HashSet<String>,
    ) -> Result<(i32, HashMap<String, f64>), LiquityV2SubgraphClientError> {
        let mut resolved = HashMap::new();

        if brands.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut unresolved_brands = vec![];
        for brand in brands.into_iter() {
            if let Some(cached_debt) = self.cache.get(&brand).await {
                resolved.insert(brand, cached_debt);
            } else {
                unresolved_brands.push(brand);
            }
        }

        if unresolved_brands.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut futures: FuturesUnordered<_> = self
            .liquity_v2_subgraph_clients
            .iter()
            .filter(|client| unresolved_brands.contains(&client.brand))
            .map(|client| client.fetch_total_debt())
            .collect();

        while let Some(result) = futures.next().await {
            let (brand, debt) = result?;
            self.cache.insert(brand.clone(), debt).await;
            resolved.insert(brand, debt);
        }

        Ok((self.chain_id, resolved))
    }
}
