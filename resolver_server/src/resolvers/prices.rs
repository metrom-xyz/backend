use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::http::ApiError;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;

use crate::resolvers::{
    coingecko::CoingeckoResolver, covalent::CovalentResolver, defillama::DefiLlamaResolver,
};

use super::utils::resolve_priceable_pool_token_prices;

pub struct PricesResolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
    data_sources: Arc<DataSourcesRegistry>,
    enable_dex_fallback: bool,
}

impl PricesResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
        data_sources: Arc<DataSourcesRegistry>,
        enable_dex_fallback: bool,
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
            enable_dex_fallback,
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
        covalent_resolver: &CovalentResolver,
    ) -> Result<HashMap<Address, f64>, ApiError> {
        let mut resolved = HashMap::new();

        if addresses.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_addresses = vec![];
        for address in addresses {
            if let Some(cached_price) = self.cache.get(&address).await {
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

        // try Coingecko by contract (curated asset platforms) first
        let coingecko_contract_prices = coingecko_resolver
            .resolve_token_prices_by_contract(
                self.chain_type,
                self.chain_id,
                new_unresolved_addresses_v1.clone(),
            )
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not resolve token prices by contract on Coingecko".into(),
                cause: Some(cause),
            })?;

        let mut new_unresolved_addresses_v2: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v1 {
            if let Some(usd_price) = coingecko_contract_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v2.insert(address);
            }
        }

        if new_unresolved_addresses_v2.is_empty() {
            return Ok(resolved);
        }

        // try Coingecko on-chain (GeckoTerminal) next
        let coingecko_onchain_prices = coingecko_resolver
            .resolve_token_prices_onchain(
                self.chain_type,
                self.chain_id,
                new_unresolved_addresses_v2.clone(),
            )
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not resolve token prices on Coingecko on-chain".into(),
                cause: Some(cause),
            })?;

        let mut new_unresolved_addresses_v3: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v2 {
            if let Some(usd_price) = coingecko_onchain_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v3.insert(address);
            }
        }

        if new_unresolved_addresses_v3.is_empty() {
            return Ok(resolved);
        }

        // try with defillama now, otherwise fallback on Covalent / dex resolution
        let defillama_resolved_prices = defillama_resolver
            .resolve(
                self.chain_type,
                self.chain_id,
                new_unresolved_addresses_v3.clone(),
            )
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not resolve token prices on DefiLlama".into(),
                cause: Some(cause),
            })?;

        let mut new_unresolved_addresses_v4: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v3 {
            if let Some(usd_price) = defillama_resolved_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v4.insert(address);
            }
        }

        if new_unresolved_addresses_v4.is_empty() {
            return Ok(resolved);
        }

        // try Covalent prices before falling back to dex
        let covalent_resolved_prices = covalent_resolver
            .resolve(
                self.chain_type,
                self.chain_id,
                new_unresolved_addresses_v4.clone(),
            )
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not resolve token prices on Covalent".into(),
                cause: Some(cause),
            })?;

        let mut new_unresolved_addresses_v5: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v4 {
            if let Some(usd_price) = covalent_resolved_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v5.insert(address);
            }
        }
        let new_unresolved_addresses_v5: Vec<Address> =
            new_unresolved_addresses_v5.into_iter().collect();

        if new_unresolved_addresses_v5.is_empty() {
            return Ok(resolved);
        }

        if !self.enable_dex_fallback {
            return Err(ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: format!(
                    "Could not resolve USD prices for {} token(s) on chain with type {} and id {} (dex fallback disabled)",
                    new_unresolved_addresses_v5.len(),
                    self.chain_type,
                    self.chain_id,
                ),
                cause: None,
            });
        }

        let base_token_addresses: Vec<Address> = self.base_tokens.keys().copied().collect();
        let mut futures: FuturesUnordered<_> = self
            .data_sources
            .priceable_dexes(self.chain_type, self.chain_id)
            .map(|(_, data_source)| {
                data_source.fetch_priceable_pools_by_tokens(
                    base_token_addresses.clone(),
                    new_unresolved_addresses_v5.clone(),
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

        for address in new_unresolved_addresses_v5 {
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
    use metrom_commons::clients::{
        coingecko::CoingeckoClient, covalent::CovalentPricesClient, defillama::DefiLlamaClient,
    };
    use metrom_commons::types::ByChainTypeAndId;
    use serde_json::json;
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{method, path, path_regex, query_param},
    };

    use super::*;

    fn platform_ids(chain_type: ChainType, chain_id: i32, slug: &str) -> ByChainTypeAndId<String> {
        let mut map: ByChainTypeAndId<String> = HashMap::new();
        map.entry(chain_type)
            .or_default()
            .insert(chain_id, slug.to_string());
        map
    }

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
            HashMap::new(),
            HashMap::new(),
            coingecko_client,
        );

        let defillama_resolver =
            DefiLlamaResolver::new(Duration::from_secs(0), defillama_client, HashMap::new());

        let covalent_client = CovalentPricesClient::new_with_base_url(
            mock_server.uri(),
            "k".into(),
        )
        .unwrap();
        let covalent_resolver =
            CovalentResolver::new(Duration::from_secs(0), covalent_client, HashMap::new());

        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            Arc::new(DataSourcesRegistry::builder().build()),
            true,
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
                &covalent_resolver,
            )
            .await
            .unwrap();

        assert_eq!(resolved.remove(&address_1).unwrap(), 1.0);
        assert_eq!(resolved.remove(&address_2).unwrap(), 1.0);
    }

    fn defillama_chain_ids(
        chain_type: ChainType,
        chain_id: i32,
        slug: &str,
    ) -> ByChainTypeAndId<String> {
        let mut map: ByChainTypeAndId<String> = HashMap::new();
        map.entry(chain_type)
            .or_default()
            .insert(chain_id, slug.to_string());
        map
    }

    fn mock_base_token_price(price: f64) -> serde_json::Value {
        json!({ "foo": { "usd": price } })
    }

    async fn setup_base_token_mock(server: &wiremock::MockServer) {
        Mock::given(method("GET"))
            .and(path("/simple/price"))
            .and(query_param("vs_currencies", "usd"))
            .and(query_param("ids", "foo"))
            .respond_with(ResponseTemplate::new(200).set_body_json(mock_base_token_price(1.0)))
            .mount(server)
            .await;
    }

    fn build_resolvers(
        mock_server_uri: String,
        base_tokens: HashMap<Address, String>,
        enable_dex_fallback: bool,
    ) -> (
        CoingeckoResolver,
        DefiLlamaResolver,
        CovalentResolver,
        PricesResolver,
    ) {
        let coingecko_client =
            CoingeckoClient::new_with_base_url(mock_server_uri.clone(), "k".into()).unwrap();
        let defillama_client = DefiLlamaClient::new_with_base_url(mock_server_uri.clone()).unwrap();
        let covalent_client =
            CovalentPricesClient::new_with_base_url(mock_server_uri, "k".into()).unwrap();
        let coingecko_resolver = CoingeckoResolver::new(
            Duration::from_secs(0),
            base_tokens.values().cloned().collect(),
            HashMap::new(),
            platform_ids(ChainType::Evm, 1, "eth"),
            coingecko_client,
        );
        let defillama_resolver = DefiLlamaResolver::new(
            Duration::from_secs(0),
            defillama_client,
            defillama_chain_ids(ChainType::Evm, 1, "ethereum"),
        );
        let covalent_resolver =
            CovalentResolver::new(Duration::from_secs(0), covalent_client, HashMap::new());
        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            Arc::new(DataSourcesRegistry::builder().build()),
            enable_dex_fallback,
        );
        (
            coingecko_resolver,
            defillama_resolver,
            covalent_resolver,
            resolver,
        )
    }

    fn coingecko_onchain_token_prices_mock(addr: Address, price: &str) -> serde_json::Value {
        json!({
            "data": {
                "id": "x",
                "type": "simple_token_price",
                "attributes": {
                    "token_prices": {
                        addr.to_string(): price
                    }
                }
            }
        })
    }

    #[tokio::test]
    async fn test_coingecko_curated_resolves_non_base_token() {
        let mock_server = wiremock::MockServer::start().await;

        let base_addr = Address::random();
        let quote_addr = Address::random();
        let mut base_tokens = HashMap::new();
        base_tokens.insert(base_addr, "foo".to_string());

        setup_base_token_mock(&mock_server).await;

        Mock::given(method("GET"))
            .and(path_regex(r"^/simple/token_price/ethereum$"))
            .and(query_param("vs_currencies", "usd"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                quote_addr.to_string(): { "usd": 8.0 }
            })))
            .mount(&mock_server)
            .await;

        let coingecko_client =
            CoingeckoClient::new_with_base_url(mock_server.uri(), "k".into()).unwrap();
        let defillama_client = DefiLlamaClient::new_with_base_url(mock_server.uri()).unwrap();
        let covalent_client =
            CovalentPricesClient::new_with_base_url(mock_server.uri(), "k".into()).unwrap();
        let cg = CoingeckoResolver::new(
            Duration::from_secs(0),
            base_tokens.values().cloned().collect(),
            platform_ids(ChainType::Evm, 1, "ethereum"),
            HashMap::new(),
            coingecko_client,
        );
        let dl =
            DefiLlamaResolver::new(Duration::from_secs(0), defillama_client, HashMap::new());
        let cv = CovalentResolver::new(Duration::from_secs(0), covalent_client, HashMap::new());
        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            Arc::new(DataSourcesRegistry::builder().build()),
            false,
        );

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver.resolve(input, &cg, &dl, &cv).await.unwrap();
        assert_eq!(resolved.remove(&base_addr).unwrap(), 1.0);
        assert_eq!(resolved.remove(&quote_addr).unwrap(), 8.0);
    }

    #[tokio::test]
    async fn test_coingecko_onchain_resolves_non_base_token() {
        let mock_server = wiremock::MockServer::start().await;

        let base_addr = Address::random();
        let quote_addr = Address::random();
        let mut base_tokens = HashMap::new();
        base_tokens.insert(base_addr, "foo".to_string());

        setup_base_token_mock(&mock_server).await;

        Mock::given(method("GET"))
            .and(path_regex(r"^/onchain/simple/networks/eth/token_price/.+$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                coingecko_onchain_token_prices_mock(quote_addr, "7.5"),
            ))
            .mount(&mock_server)
            .await;

        let (cg, dl, cv, resolver) = build_resolvers(mock_server.uri(), base_tokens, false);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver.resolve(input, &cg, &dl, &cv).await.unwrap();
        assert_eq!(resolved.remove(&base_addr).unwrap(), 1.0);
        assert_eq!(resolved.remove(&quote_addr).unwrap(), 7.5);
        assert!(resolved.is_empty());
    }

    #[tokio::test]
    async fn test_defillama_resolves_when_coingecko_onchain_misses() {
        let mock_server = wiremock::MockServer::start().await;

        let base_addr = Address::random();
        let quote_addr = Address::random();
        let mut base_tokens = HashMap::new();
        base_tokens.insert(base_addr, "foo".to_string());

        setup_base_token_mock(&mock_server).await;

        Mock::given(method("GET"))
            .and(path_regex(r"^/onchain/simple/networks/eth/token_price/.+$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "id": "x",
                    "type": "simple_token_price",
                    "attributes": { "token_prices": {} }
                }
            })))
            .mount(&mock_server)
            .await;

        Mock::given(method("GET"))
            .and(path_regex(r"^/prices/current/.+$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "coins": {
                    format!("ethereum:{}", quote_addr): { "price": 3.25 }
                }
            })))
            .mount(&mock_server)
            .await;

        let (cg, dl, cv, resolver) = build_resolvers(mock_server.uri(), base_tokens, false);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver.resolve(input, &cg, &dl, &cv).await.unwrap();
        assert_eq!(resolved.remove(&base_addr).unwrap(), 1.0);
        assert_eq!(resolved.remove(&quote_addr).unwrap(), 3.25);
    }

    #[tokio::test]
    async fn test_error_when_all_sources_miss_and_dex_disabled() {
        let mock_server = wiremock::MockServer::start().await;

        let base_addr = Address::random();
        let quote_addr = Address::random();
        let mut base_tokens = HashMap::new();
        base_tokens.insert(base_addr, "foo".to_string());

        setup_base_token_mock(&mock_server).await;

        Mock::given(method("GET"))
            .and(path_regex(r"^/onchain/simple/networks/eth/token_price/.+$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "id": "x",
                    "type": "simple_token_price",
                    "attributes": { "token_prices": {} }
                }
            })))
            .mount(&mock_server)
            .await;

        let bogus_addr = Address::random();
        Mock::given(method("GET"))
            .and(path_regex(r"^/prices/current/.+$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "coins": {
                    format!("ethereum:{}", bogus_addr): { "price": 0.0 }
                }
            })))
            .mount(&mock_server)
            .await;

        let (cg, dl, cv, resolver) = build_resolvers(mock_server.uri(), base_tokens, false);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let err = resolver.resolve(input, &cg, &dl, &cv).await.unwrap_err();
        assert!(
            err.message.contains("dex fallback disabled"),
            "unexpected error: {}",
            err.message
        );
    }

    #[tokio::test]
    async fn test_covalent_resolves_when_defillama_misses() {
        let mock_server = wiremock::MockServer::start().await;

        let base_addr = Address::random();
        let quote_addr = Address::random();
        let mut base_tokens = HashMap::new();
        base_tokens.insert(base_addr, "foo".to_string());

        setup_base_token_mock(&mock_server).await;

        Mock::given(method("GET"))
            .and(path_regex(r"^/onchain/simple/networks/eth/token_price/.+$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "id": "x",
                    "type": "simple_token_price",
                    "attributes": { "token_prices": {} }
                }
            })))
            .mount(&mock_server)
            .await;

        let bogus_addr = Address::random();
        Mock::given(method("GET"))
            .and(path_regex(r"^/prices/current/.+$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "coins": {
                    format!("ethereum:{}", bogus_addr): { "price": 0.0 }
                }
            })))
            .mount(&mock_server)
            .await;

        Mock::given(method("GET"))
            .and(path_regex(
                r"^/v1/pricing/historical_by_addresses_v2/eth-mainnet/USD/.+/$",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    {
                        "contract_address": quote_addr.to_string(),
                        "items": [{ "price": 9.99 }]
                    }
                ],
                "error": false,
                "error_message": null
            })))
            .mount(&mock_server)
            .await;

        let coingecko_client =
            CoingeckoClient::new_with_base_url(mock_server.uri(), "k".into()).unwrap();
        let defillama_client = DefiLlamaClient::new_with_base_url(mock_server.uri()).unwrap();
        let covalent_client =
            CovalentPricesClient::new_with_base_url(mock_server.uri(), "k".into()).unwrap();
        let cg = CoingeckoResolver::new(
            Duration::from_secs(0),
            base_tokens.values().cloned().collect(),
            HashMap::new(),
            platform_ids(ChainType::Evm, 1, "eth"),
            coingecko_client,
        );
        let dl = DefiLlamaResolver::new(
            Duration::from_secs(0),
            defillama_client,
            defillama_chain_ids(ChainType::Evm, 1, "ethereum"),
        );
        let cv = CovalentResolver::new(
            Duration::from_secs(0),
            covalent_client,
            defillama_chain_ids(ChainType::Evm, 1, "eth-mainnet"),
        );
        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            Arc::new(DataSourcesRegistry::builder().build()),
            false,
        );

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver.resolve(input, &cg, &dl, &cv).await.unwrap();
        assert_eq!(resolved.remove(&base_addr).unwrap(), 1.0);
        assert_eq!(resolved.remove(&quote_addr).unwrap(), 9.99);
    }

}
