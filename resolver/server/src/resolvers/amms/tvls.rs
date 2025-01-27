use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use moka::future::Cache;
use thiserror::Error;

use crate::{
    resolvers::{
        prices::{PricesResolver, ResolveBaseTokenUsdPricesError},
        utils::resolve_priceable_pools_tvl,
    },
    subgraph::amms::AmmSubgraphClient,
};

#[derive(Error, Debug)]
pub enum ResolveAmmPoolTvlsError {
    #[error("Could not fetch priced AMM pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not resolve token prices on chain with id {0}")]
    ResolvePrices(i32, #[source] ResolveBaseTokenUsdPricesError),
}

pub struct AmmPoolTvlsResolver {
    chain_id: i32,
    cache: Cache<Address, f64>,
    amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
    minimum_base_token_usd_liquidity: f64,
}

impl AmmPoolTvlsResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
        minimum_base_token_usd_liquidity: f64,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            amm_subgraph_clients,
            minimum_base_token_usd_liquidity,
        })
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
        prices_resolver: &PricesResolver,
    ) -> Result<(i32, HashMap<Address, f64>), ResolveAmmPoolTvlsError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut unresolved_addresses = vec![];
        for address in addresses.into_iter() {
            if let Some(cached_tvl) = self.cache.get(&address).await {
                resolved.insert(address, cached_tvl);
            } else {
                unresolved_addresses.push(address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut futures: FuturesUnordered<_> = self
            .amm_subgraph_clients
            .iter()
            .map(|client| client.fetch_priceable_pools_by_addresses(unresolved_addresses.clone()))
            .collect();

        let mut priceable_pools = vec![];
        while let Some(result) = futures.next().await {
            priceable_pools.extend(
                result
                    .map_err(|err| ResolveAmmPoolTvlsError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let base_token_usd_prices = prices_resolver
            .resolve_base_token_usd_prices()
            .await
            .map_err(|err| ResolveAmmPoolTvlsError::ResolvePrices(self.chain_id, err))?;

        let resolved = resolve_priceable_pools_tvl(
            priceable_pools,
            self.minimum_base_token_usd_liquidity,
            &base_token_usd_prices,
        );

        for (address, usd_tvl) in resolved.iter() {
            self.cache.insert(*address, *usd_tvl).await;
        }

        Ok((self.chain_id, resolved))
    }
}
