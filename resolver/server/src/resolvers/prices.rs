use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::{
    defillama::{DefiLlamaClient, FetchPricesError},
    subgraph::SubgraphQueryError,
    GetRetryableRpcHttpClientError,
};
use moka::future::Cache;
use thiserror::Error;

use crate::subgraphs::amm::{AmmSubgraphClient, PricedPool};

#[derive(Error, Debug)]
pub enum FetchBasePricesError {
    #[error("Could not fetch base token USD prices from DefiLlama")]
    Fetch(#[source] FetchPricesError),
    #[error("Could not map DefiLlama id {0} back to address")]
    Resolve(String),
}

#[derive(Error, Debug)]
pub enum ResolveQuotePricesError {
    #[error("Could not find USD price for base token {0}")]
    MissingBaseTokenUsdPrice(Address),
}

#[derive(Error, Debug)]
pub enum ResolvePricesError {
    #[error("Could not fetch base token USD prices")]
    FetchBasePrices(#[source] FetchBasePricesError),
    #[error("Could not fetch priced pools fromo subgraph on chain with id {0}")]
    Subgraph(i32, #[source] SubgraphQueryError),
    #[error("Could not resolve quote token USD prices")]
    ResolveQuotePrices(ResolveQuotePricesError),
}

pub struct PricesResolver {
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
    defillama_client: Arc<DefiLlamaClient>,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    minimum_base_token_usd_liquidity: f64,
}

impl PricesResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
        defillama_client: Arc<DefiLlamaClient>,
        amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
        minimum_base_token_usd_liquidity: f64,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            base_tokens,
            defillama_client,
            amm_subgraph_clients,
            minimum_base_token_usd_liquidity,
        })
    }

    async fn fetch_base_token_usd_prices(
        &self,
    ) -> Result<HashMap<Address, f64>, FetchBasePricesError> {
        let mut resolved = HashMap::new();

        let mut to_be_fetched = HashMap::new();
        for (address, defillama_id) in self.base_tokens.iter() {
            if let Some(cached_base_token_price) = self.cache.get(address).await {
                resolved.insert(*address, cached_base_token_price);
            } else {
                to_be_fetched.insert(defillama_id.clone(), *address);
            }
        }

        if to_be_fetched.is_empty() {
            return Ok(resolved);
        }

        for (id, usd_price) in self
            .defillama_client
            .fetch_prices(to_be_fetched.keys().cloned().collect())
            .await
            .map_err(FetchBasePricesError::Fetch)?
            .into_iter()
        {
            let address = to_be_fetched
                .remove(&id)
                .ok_or(FetchBasePricesError::Resolve(id))?;
            self.cache.insert(address, usd_price).await;
            resolved.insert(address, usd_price);
        }

        Ok(resolved)
    }

    async fn resolve_quote_token_usd_prices(
        &self,
        quote_token_addresses: Vec<Address>,
        base_token_usd_prices: HashMap<Address, f64>,
        priced_pools: Vec<PricedPool>,
    ) -> Result<HashMap<Address, f64>, ResolveQuotePricesError> {
        let mut quote_token_usd_prices = HashMap::new();
        for priced_pool in priced_pools.into_iter() {
            let (base_token, quote_token) =
                if quote_token_addresses.contains(&priced_pool.token0.address) {
                    (priced_pool.token1, priced_pool.token0)
                } else {
                    (priced_pool.token0, priced_pool.token1)
                };

            let base_token_usd_price = base_token_usd_prices.get(&base_token.address).ok_or(
                ResolveQuotePricesError::MissingBaseTokenUsdPrice(base_token.address),
            )?;
            let base_token_usd_liquidity = base_token.tvl * base_token_usd_price;
            if base_token_usd_liquidity < self.minimum_base_token_usd_liquidity
                || quote_token_usd_prices
                    .get(&quote_token.address)
                    .is_some_and(|(_, previous_base_token_usd_liquidity)| {
                        previous_base_token_usd_liquidity >= &base_token_usd_liquidity
                    })
            {
                continue;
            }

            let quote_token_usd_price = base_token_usd_price * quote_token.price;

            quote_token_usd_prices.insert(
                quote_token.address,
                (quote_token_usd_price, base_token_usd_liquidity),
            );
        }

        let mut resolved = HashMap::new();
        for (address, (usd_price, _)) in quote_token_usd_prices.into_iter() {
            resolved.insert(address, usd_price);
            self.cache.insert(address, usd_price).await;
        }

        Ok(resolved)
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<(i32, HashMap<Address, f64>), ResolvePricesError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut unresolved_addresses = vec![];
        for address in addresses.into_iter() {
            if let Some(cached_price) = self.cache.get(&address).await {
                resolved.insert(address, cached_price);
            } else {
                unresolved_addresses.push(address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let base_token_usd_prices = self
            .fetch_base_token_usd_prices()
            .await
            .map_err(ResolvePricesError::FetchBasePrices)?;

        // in case some of the unpriced tokens are base tokens let's directly
        // set their price without fetching info from the subgraph
        let unresolved_addresses: Vec<Address> = unresolved_addresses
            .into_iter()
            .filter(|address| {
                if let Some(usd_price) = base_token_usd_prices.get(address) {
                    resolved.insert(*address, *usd_price);
                    false
                } else {
                    true
                }
            })
            .collect();

        if unresolved_addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let base_token_addresses: Vec<Address> = self
            .base_tokens
            .iter()
            .map(|(address, _)| *address)
            .collect();
        let mut futures: FuturesUnordered<_> = self
            .amm_subgraph_clients
            .iter()
            .map(|client| {
                client.fetch_priced_pools_by_tokens(
                    base_token_addresses.clone(),
                    unresolved_addresses.clone(),
                )
            })
            .collect();

        let mut priced_pools = vec![];
        while let Some(result) = futures.next().await {
            priced_pools.extend(
                result
                    .map_err(|err| ResolvePricesError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let quote_token_prices = self
            .resolve_quote_token_usd_prices(
                unresolved_addresses,
                base_token_usd_prices,
                priced_pools,
            )
            .await
            .map_err(ResolvePricesError::ResolveQuotePrices)?;

        resolved.extend(quote_token_prices.into_iter());

        Ok((self.chain_id, resolved))
    }
}
