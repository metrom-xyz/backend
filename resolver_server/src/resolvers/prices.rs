use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::address;
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::http::ApiError;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;

use crate::resolvers::{coingecko::CoingeckoResolver, defillama::DefiLlamaResolver};

use super::utils::resolve_priceable_pool_token_prices;

const OPRO_BASE_TOKEN_ADDRESS: Address =
    Address::B160(address!("2924fF6Be6eBBcdB7ff251CddA4563069b1AA931"));

pub struct PricesResolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
    data_sources: Arc<DataSourcesRegistry>,
}

impl PricesResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
        data_sources: Arc<DataSourcesRegistry>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            base_tokens,
            data_sources,
        }
    }

    pub async fn resolve_base_token_usd_prices(
        &self,
        coingecko_resolver: &CoingeckoResolver,
    ) -> Result<HashMap<Address, f64>, ApiError> {
        let mut resolved = HashMap::new();

        let fetched = coingecko_resolver
            .resolve()
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not fetch base token USD prices from Coingecko".into(),
                cause: Some(cause),
            })?;

        for (address, coingecko_id) in &self.base_tokens {
            let usd_price = fetched.get(coingecko_id).ok_or_else(|| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not find resolved USD price for base token with Coingecko id {coingecko_id} and address {address}",
                ),
                cause: None,
            })?;
            resolved.insert(*address, *usd_price);
            self.cache.insert(*address, *usd_price).await;
        }

        Ok(resolved)
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
    ) -> Result<HashMap<Address, f64>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_addresses = vec![];
        for address in addresses {
            // TODO: this is a special hardcoding to allow Hydrex to create test, mocked campaigns
            // using their dummy oPRO tokens. As soon as these campaigns end, this condition should
            // be removed too
            if address == OPRO_BASE_TOKEN_ADDRESS {
                resolved.insert(address, 0.0000000001);
            } else if let Some(cached_price) = self.cache.get(&address).await {
                resolved.insert(address, cached_price);
            } else {
                unresolved_addresses.push(address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let base_token_usd_prices = self
            .resolve_base_token_usd_prices(coingecko_resolver)
            .await?;

        // in case some of the unpriced tokens are base tokens let's directly
        // set their price without fetching info from the data source
        let mut new_unresolved_addresses_v1: HashSet<Address> = HashSet::new();
        for address in unresolved_addresses {
            if let Some(usd_price) = base_token_usd_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v1.insert(address);
            }
        }

        if new_unresolved_addresses_v1.is_empty() {
            return Ok(resolved);
        }

        // try with defillama now, otherwise fallback on "manual" dex based resolution
        let defillama_resolved_prices = defillama_resolver
            .resolve(
                self.chain_type,
                self.chain_id,
                new_unresolved_addresses_v1.clone(),
            )
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not resolve token prices on DefiLlama".into(),
                cause: Some(cause),
            })?;

        let mut new_unresolved_addresses_v2: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v1 {
            if let Some(usd_price) = defillama_resolved_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v2.insert(address);
            }
        }
        let new_unresolved_addresses_v2: Vec<Address> =
            new_unresolved_addresses_v2.into_iter().collect();

        let base_token_addresses: Vec<Address> = self.base_tokens.keys().copied().collect();
        let mut futures: FuturesUnordered<_> = self
            .data_sources
            .priceable_dexes(self.chain_type, self.chain_id)
            .map(|(_, data_source)| {
                data_source.fetch_priceable_pools_by_tokens(
                    base_token_addresses.clone(),
                    new_unresolved_addresses_v2.clone(),
                )
            })
            .collect();

        let mut priceable_pools = HashMap::new();
        while let Some(result) = futures.next().await {
            let pools = result.map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not fetch priceable pools from data source on chain with id {}",
                    self.chain_id,
                ),
                cause: Some(cause),
            })?;
            priceable_pools.extend(pools);
        }

        let resolved_prices =
            resolve_priceable_pool_token_prices(&priceable_pools, None, &base_token_usd_prices);

        for address in new_unresolved_addresses_v2 {
            let usd_price = resolved_prices.get(&address).ok_or_else(|| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "No resolved USD price for token with address {} in chain with type {} and id {}",
                    address, self.chain_type, self.chain_id,
                ),
                cause: None,
            })?;
            resolved.insert(address, *usd_price);
            self.cache.insert(address, *usd_price).await;
        }

        Ok(resolved)
    }
}

#[cfg(test)]
mod test {
    use metrom_commons::clients::{coingecko::CoingeckoClient, defillama::DefiLlamaClient};
    use serde_json::json;
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    use super::*;

    #[tokio::test]
    async fn test_multiple_base_tokens_same_coingecko_id() {
        let mock_server = wiremock::MockServer::start().await;
        let coingecko_client =
            CoingeckoClient::new_with_base_url(mock_server.uri(), "foo".into()).unwrap();
        let defillama_client = DefiLlamaClient::new_with_base_url(mock_server.uri()).unwrap();
        let mut base_tokens = HashMap::new();

        let address_1 = Address::random();
        base_tokens.insert(address_1, "foo".to_string());

        let address_2 = Address::random();
        base_tokens.insert(address_2, "foo".to_string());

        let base_token_coingecko_ids = base_tokens.values().cloned().collect();
        let base_token_addresses = base_tokens.keys().copied().collect();

        let coingecko_resolver = CoingeckoResolver::new(
            Duration::from_secs(0),
            base_token_coingecko_ids,
            coingecko_client,
        );

        let defillama_resolver =
            DefiLlamaResolver::new(Duration::from_secs(0), defillama_client, HashMap::new());

        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            Arc::new(DataSourcesRegistry::builder().build()),
        );

        Mock::given(method("GET"))
            .and(path("/simple/price"))
            .and(query_param("vs_currencies", "usd"))
            .and(query_param("ids", "foo"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "foo": {
                    "usd": 1.0
                }
            })))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let mut resolved = resolver
            .resolve(
                base_token_addresses,
                &coingecko_resolver,
                &defillama_resolver,
            )
            .await
            .unwrap();

        assert_eq!(resolved.remove(&address_1).unwrap(), 1.0);
        assert_eq!(resolved.remove(&address_2).unwrap(), 1.0);
    }
}
