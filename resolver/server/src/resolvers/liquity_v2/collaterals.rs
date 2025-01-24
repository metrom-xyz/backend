use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::primitives::{map::HashSet, Address};
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use metrom_resolver_commons::LiquityV2Collateral;
use moka::future::Cache;
use thiserror::Error;

use crate::{
    resolvers::prices::{PricesResolver, ResolvePricesError},
    subgraph::liquity_v2::{LiquityV2SubgraphClient, LiquityV2SubgraphClientError},
};

#[derive(Error, Debug)]
pub enum ResolveLiquityV2CollateralsError {
    #[error("Could not fetch collaterals from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] LiquityV2SubgraphClientError),
    #[error("Could not find resolved prices")]
    ResolvePrices(#[source] ResolvePricesError),
    #[error("Could not find resolved price for token with address {0}")]
    MissingPrice(Address),
}

pub struct LiquityV2CollateralsResolver {
    chain_id: i32,
    cache: Cache<String, HashMap<Address, LiquityV2Collateral>>,
    liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
}

impl LiquityV2CollateralsResolver {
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
        prices_resolver: &PricesResolver,
    ) -> Result<
        (i32, HashMap<String, HashMap<Address, LiquityV2Collateral>>),
        ResolveLiquityV2CollateralsError,
    > {
        let mut resolved = HashMap::new();

        if brands.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut unresolved_brands = vec![];
        for brand in brands.into_iter() {
            if let Some(cached_collaterals) = self.cache.get(&brand).await {
                resolved.insert(brand, cached_collaterals);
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
            .map(|client| client.fetch_collaterals())
            .collect();

        let mut partially_resolved_by_brand = HashMap::new();
        while let Some(result) = futures.next().await {
            let (brand, collaterals) = result
                .map_err(|err| ResolveLiquityV2CollateralsError::Subgraph(self.chain_id, err))?;

            partially_resolved_by_brand.insert(brand, collaterals);
        }

        let (_, resolved_prices) = prices_resolver
            .resolve(partially_resolved_by_brand.iter().fold(
                HashSet::new(),
                |mut acc, (_, collaterals)| {
                    acc.extend(collaterals.keys());
                    acc
                },
            ))
            .await
            .map_err(ResolveLiquityV2CollateralsError::ResolvePrices)?;

        let mut to_cache = HashMap::new();
        for (brand, partial_collaterals) in partially_resolved_by_brand.into_iter() {
            let mut collaterals = HashMap::new();
            for (address, partial_collateral) in partial_collaterals.into_iter() {
                let resolved_price = resolved_prices
                    .get(&address)
                    .ok_or(ResolveLiquityV2CollateralsError::MissingPrice(address))?;

                collaterals.insert(
                    address,
                    LiquityV2Collateral {
                        decimals: partial_collateral.decimals,
                        symbol: partial_collateral.symbol,
                        name: partial_collateral.name,
                        tvl: partial_collateral.deposited_raw.into(),
                        usd_tvl: partial_collateral.deposited * *resolved_price,
                        debt: partial_collateral.debt,
                    },
                );
            }

            resolved.insert(brand.clone(), collaterals.clone());
            to_cache.insert(brand, collaterals);
        }

        Ok((self.chain_id, resolved))
    }
}
