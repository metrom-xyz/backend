use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use anyhow::Context;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::{
    clients::defillama::DefiLlamaClient, subgraphs::amms::PriceableAmmSubgraphClient,
};
use moka::future::Cache;

use super::utils::resolve_priceable_pool_token_prices;

pub struct PricesResolver {
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
    defillama_client: Arc<DefiLlamaClient>,
    amm_subgraph_clients: Arc<Vec<Box<dyn PriceableAmmSubgraphClient>>>,
}

impl PricesResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
        defillama_client: Arc<DefiLlamaClient>,
        amm_subgraph_clients: Arc<Vec<Box<dyn PriceableAmmSubgraphClient>>>,
    ) -> Self {
        Self {
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            base_tokens,
            defillama_client,
            amm_subgraph_clients,
        }
    }

    pub async fn resolve_base_token_usd_prices(&self) -> anyhow::Result<HashMap<Address, f64>> {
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
            .context("Could not fetch base token USD prices from DefiLlama")?
            .into_iter()
        {
            for address in to_be_fetched
                .remove(&id)
                .with_context(|| format!("Could not map DefiLlama id {id} back to address"))?
                .into_iter()
            {
                self.cache.insert(address, usd_price).await;
                resolved.insert(address, usd_price);
            }
        }

        Ok(resolved)
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<(i32, HashMap<Address, f64>)> {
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
            .context("Could not fetch base token USD prices")?;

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
                client.fetch_priceable_pools_by_tokens(
                    base_token_addresses.clone(),
                    unresolved_addresses.clone(),
                )
            })
            .collect();

        let mut priceable_pools = HashMap::new();
        while let Some(result) = futures.next().await {
            priceable_pools.extend(
                result
                    .with_context(|| {
                        format!(
                            "Could not fetch priceable pools from subgraph on chain with id {}",
                            self.chain_id
                        )
                    })?
                    .into_iter(),
            );
        }

        let resolved_prices =
            resolve_priceable_pool_token_prices(&priceable_pools, None, &base_token_usd_prices);

        for address in unresolved_addresses.into_iter() {
            if let Some(usd_price) = resolved_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            }
        }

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
        );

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
