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
    defillama::{DefiLlamaClient, FetchPricesError},
    subgraphs::amms::{AmmSubgraphClient, AmmSubgraphClientError, PricedPool},
};

#[derive(Error, Debug)]
pub enum ResolveBaseTokenUsdPricesError {
    #[error("Could not fetch base token USD prices from DefiLlama")]
    Fetch(#[source] FetchPricesError),
    #[error("Could not map DefiLlama id {0} back to address")]
    Resolve(String),
}

#[derive(Error, Debug)]
pub enum ResolvePricesError {
    #[error("Could not fetch base token USD prices")]
    FetchBasePrices(#[source] ResolveBaseTokenUsdPricesError),
    #[error("Could not fetch priced pools fromo subgraph on chain with id {0}")]
    Subgraph(i32, #[source] AmmSubgraphClientError),
}

pub struct PricesResolver {
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
    defillama_client: Arc<DefiLlamaClient>,
    amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
    minimum_base_token_usd_liquidity: f64,
}

impl PricesResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
        defillama_client: Arc<DefiLlamaClient>,
        amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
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

    pub async fn resolve_base_token_usd_prices(
        &self,
    ) -> Result<HashMap<Address, f64>, ResolveBaseTokenUsdPricesError> {
        let mut resolved = HashMap::new();

        let mut to_be_fetched: HashMap<String, Vec<Address>> = HashMap::new();
        for (address, defillama_id) in self.base_tokens.iter() {
            if let Some(cached_base_token_price) = self.cache.get(address).await {
                resolved.insert(*address, cached_base_token_price);
            } else {
                to_be_fetched
                    .entry(defillama_id.clone())
                    .or_default()
                    .push(*address);
            }
        }

        if to_be_fetched.is_empty() {
            return Ok(resolved);
        }

        for (id, usd_price) in self
            .defillama_client
            .fetch_prices(to_be_fetched.keys().cloned().collect())
            .await
            .map_err(ResolveBaseTokenUsdPricesError::Fetch)?
            .into_iter()
        {
            for address in to_be_fetched
                .remove(&id)
                .ok_or(ResolveBaseTokenUsdPricesError::Resolve(id))?
                .into_iter()
            {
                self.cache.insert(address, usd_price).await;
                resolved.insert(address, usd_price);
            }
        }

        Ok(resolved)
    }

    async fn resolve_quote_token_usd_prices(
        &self,
        quote_token_addresses: Vec<Address>,
        base_token_usd_prices: HashMap<Address, f64>,
        priced_pools: Vec<PricedPool>,
    ) -> HashMap<Address, f64> {
        let mut quote_token_usd_prices = HashMap::new();
        for priced_pool in priced_pools.into_iter() {
            let (aggregate_base_token_usd_tvl, valid_usd_tvl_measurements_count, quote_tokens) =
                priced_pool
                    .tokens
                    .into_iter()
                    .fold((0.0, 0usize, vec![]), |mut acc, token| {
                        if let Some(base_token_usd_prices) =
                            base_token_usd_prices.get(&token.address)
                        {
                            acc.0 += base_token_usd_prices * token.tvl;
                            acc.1 += 1;
                        } else if quote_token_addresses.contains(&token.address) {
                            acc.2.push(token);
                        }

                        acc
                    });

            if aggregate_base_token_usd_tvl < self.minimum_base_token_usd_liquidity {
                continue;
            }

            let average_base_token_usd_tvl =
                aggregate_base_token_usd_tvl / valid_usd_tvl_measurements_count as f64;

            for quote_token in quote_tokens.into_iter() {
                if quote_token_usd_prices
                    .get(&quote_token.address)
                    .is_some_and(|(_, previous_base_tokens_usd_liquidity)| {
                        previous_base_tokens_usd_liquidity >= &aggregate_base_token_usd_tvl
                    })
                {
                    continue;
                }

                quote_token_usd_prices.insert(
                    quote_token.address,
                    (
                        average_base_token_usd_tvl / quote_token.tvl,
                        aggregate_base_token_usd_tvl,
                    ),
                );
            }
        }

        let mut resolved = HashMap::new();
        for (address, (usd_price, _)) in quote_token_usd_prices.into_iter() {
            resolved.insert(address, usd_price);
            self.cache.insert(address, usd_price).await;
        }

        resolved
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
            .resolve_base_token_usd_prices()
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

        let base_token_addresses: Vec<Address> = self.base_tokens.keys().copied().collect();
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
            .await;

        resolved.extend(quote_token_prices.into_iter());

        Ok((self.chain_id, resolved))
    }
}

#[cfg(test)]
mod test {
    use serde_json::json;
    use wiremock::{
        matchers::{method, path},
        Mock, ResponseTemplate,
    };

    use super::*;

    #[tokio::test]
    async fn test_multiple_base_tokens_same_defillama_id() {
        let mock_server = wiremock::MockServer::start().await;
        let defillama_client = DefiLlamaClient::new(mock_server.uri()).unwrap();
        let mut base_tokens = HashMap::new();

        let address_1 = Address::random();
        base_tokens.insert(address_1, "coingecko:foo".to_string());

        let address_2 = Address::random();
        base_tokens.insert(address_2, "coingecko:foo".to_string());

        let resolver = PricesResolver::new(
            1,
            Duration::from_secs(0),
            base_tokens,
            Arc::new(defillama_client),
            Arc::new(vec![]),
            0.0,
        )
        .unwrap();

        Mock::given(method("GET"))
            .and(path("/prices/current/coingecko:foo"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "coins": {
                    "coingecko:foo": {
                        "price": 1.0
                    }
                }
            })))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let mut resolved = resolver.resolve_base_token_usd_prices().await.unwrap();

        assert_eq!(resolved.remove(&address_1).unwrap(), 1.0);
        assert_eq!(resolved.remove(&address_2).unwrap(), 1.0);
    }
}
