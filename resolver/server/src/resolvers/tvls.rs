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

use crate::subgraphs::amm::AmmSubgraphClient;

use super::prices::{PricesResolver, ResolvePricesError};

#[derive(Error, Debug)]
pub enum ResolveTvlsError {
    #[error("Could not fetch priced pools fromo subgraph on chain with id {0}")]
    Subgraph(i32, #[source] SubgraphQueryError),
    #[error("Could not resolve token prices on chain with id {0}")]
    ResolvePrices(i32, #[source] ResolvePricesError),
}

pub struct TvlsResolver {
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
}

impl TvlsResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
        amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            base_tokens,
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

        let (_, base_token_usd_prices) = prices_resolver
            .resolve(
                self.base_tokens
                    .iter()
                    .map(|(address, _)| *address)
                    .collect(),
            )
            .await
            .map_err(|err| ResolveTvlsError::ResolvePrices(self.chain_id, err))?;

        for priced_pool in priced_pools.iter() {
            let token0_usd_price = base_token_usd_prices.get(&priced_pool.token0.address);
            let token1_usd_price = base_token_usd_prices.get(&priced_pool.token1.address);

            let tvl = match (token0_usd_price, token1_usd_price) {
                (None, None) => {
                    // a price could not be determined for both tokens in the pool, skip
                    continue;
                }
                (Some(token0_usd_price), Some(token1_usd_price)) => {
                    // both tokens in the pool are base tokens: sum the usd amounts
                    (priced_pool.token0.tvl * token0_usd_price)
                        + (priced_pool.token1.tvl * token1_usd_price)
                }
                (Some(token0_usd_price), None) => {
                    // in this case only the token 0 is a base token: calculate its usd
                    // value and duplicate it
                    (priced_pool.token0.tvl * token0_usd_price) * 2.0
                }
                (None, Some(token1_usd_price)) => {
                    // in this case only the token 1 is a base token: calculate its usd
                    // value and duplicate it
                    (priced_pool.token1.tvl * token1_usd_price) * 2.0
                }
            };

            resolved.insert(priced_pool.address, tvl);
            self.cache.insert(priced_pool.address, tvl).await;
        }

        Ok((self.chain_id, resolved))
    }
}
