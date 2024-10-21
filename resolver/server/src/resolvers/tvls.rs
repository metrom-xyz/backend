use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::{subgraph::SubgraphQueryError, GetRetryableRpcHttpClientError};
use moka::future::Cache;
use thiserror::Error;

use crate::subgraphs::amms::AmmSubgraphClient;

use super::prices::{PricesResolver, ResolveBaseTokenUsdPricesError};

#[derive(Error, Debug)]
pub enum ResolveTvlsError {
    #[error("Could not fetch priced pools fromo subgraph on chain with id {0}")]
    Subgraph(i32, #[source] SubgraphQueryError),
    #[error("Could not resolve token prices on chain with id {0}")]
    ResolvePrices(i32, #[source] ResolveBaseTokenUsdPricesError),
}

pub struct TvlsResolver {
    chain_id: i32,
    cache: Cache<Address, f64>,
    amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
}

impl TvlsResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            amm_subgraph_clients,
        })
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
        prices_resolver: &PricesResolver,
    ) -> Result<(i32, HashMap<Address, f64>), ResolveTvlsError> {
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
            .map(|client| client.fetch_priced_pools_by_addresses(unresolved_addresses.clone()))
            .collect();

        let mut priced_pools = vec![];
        while let Some(result) = futures.next().await {
            priced_pools.extend(
                result
                    .map_err(|err| ResolveTvlsError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let base_token_usd_prices = prices_resolver
            .resolve_base_token_usd_prices()
            .await
            .map_err(|err| ResolveTvlsError::ResolvePrices(self.chain_id, err))?;

        for priced_pool in priced_pools.iter() {
            let token_usd_tvls: Vec<Option<f64>> = priced_pool
                .tokens
                .iter()
                .map(|token| {
                    base_token_usd_prices
                        .get(&token.address)
                        .map(|usd_price| usd_price * token.tvl)
                })
                .collect();

            // in the following code we calculate the average USD TVL of one token in the pool and multiply it by the
            // amount of tokens in the pool if no valid TVL measurement was found (i.e. no base token is in the pool, we just skip)
            let valid_usd_tvl_measurements_count = token_usd_tvls.iter().filter_map(|&x| x).count();
            if valid_usd_tvl_measurements_count == 0 {
                continue;
            }

            let total_usd_tvl: f64 = token_usd_tvls.iter().filter_map(|&x| x).sum();
            let average_token_usd_tvl = total_usd_tvl / valid_usd_tvl_measurements_count as f64;

            let usd_tvl = average_token_usd_tvl * priced_pool.tokens.len() as f64;

            resolved.insert(priced_pool.address, usd_tvl);
            self.cache.insert(priced_pool.address, usd_tvl).await;
        }

        Ok((self.chain_id, resolved))
    }
}
