use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::http::ApiError;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_commons::utils::humanize_u256;
use moka::future::Cache;

use crate::resolvers::{
    coingecko::CoingeckoResolver, covalent::CovalentResolver, defillama::DefiLlamaResolver,
    tokens::TokensResolver,
};

pub struct PricesResolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
}

impl PricesResolver {
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            base_tokens,
        }
    }

    pub async fn resolve_base_token_usd_prices(
        &self,
        coingecko_resolver: &CoingeckoResolver,
    ) -> HashMap<Address, f64> {
        let fetched = match coingecko_resolver.resolve().await {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not fetch base token USD prices from Coingecko, continuing cascade: {err:?}",
                );
                return HashMap::new();
            }
        };

        let mut resolved = HashMap::new();
        for (address, coingecko_id) in &self.base_tokens {
            if let Some(usd_price) = fetched.get(coingecko_id) {
                resolved.insert(*address, *usd_price);
                self.cache.insert(*address, *usd_price).await;
            } else {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    %address,
                    coingecko_id,
                    "Base token not present in Coingecko response, falling through",
                );
            }
        }
        resolved
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        covalent_resolver: &CovalentResolver,
        tokens_resolver: &TokensResolver,
        chain_adapter_client: &ChainAdapterClient,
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

        let base_token_usd_prices = self.resolve_base_token_usd_prices(coingecko_resolver).await;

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

        // Fire Coingecko-by-contract, Coingecko-on-chain, DefiLlama, and the
        // Geckoterminal pools probe in parallel against the full unresolved
        // set. Each provider answers independently; we merge token prices
        // with a priority order (CG-contract > CG-onchain > DefiLlama) so
        // curated sources win when more than one provider has a price for
        // the same address. Pool reserves feed the LP fallback stage further
        // down and are only consumed for addresses no other stage priced.
        let (
            coingecko_contract_prices,
            coingecko_onchain_prices,
            defillama_resolved_prices,
            pool_reserves_in_usd,
        ) = futures::join!(
            async {
                match coingecko_resolver
                    .resolve_token_prices_by_contract(
                        self.chain_type,
                        self.chain_id,
                        new_unresolved_addresses_v1.clone(),
                    )
                    .await
                {
                    Ok(p) => p,
                    Err(err) => {
                        tracing::warn!(
                            chain_type = %self.chain_type,
                            chain_id = self.chain_id,
                            "Could not resolve token prices by contract on Coingecko, continuing cascade: {err:?}",
                        );
                        HashMap::new()
                    }
                }
            },
            async {
                match coingecko_resolver
                    .resolve_token_prices_onchain(
                        self.chain_type,
                        self.chain_id,
                        new_unresolved_addresses_v1.clone(),
                    )
                    .await
                {
                    Ok(p) => p,
                    Err(err) => {
                        tracing::warn!(
                            chain_type = %self.chain_type,
                            chain_id = self.chain_id,
                            "Could not resolve token prices on Coingecko on-chain, continuing cascade: {err:?}",
                        );
                        HashMap::new()
                    }
                }
            },
            async {
                match defillama_resolver
                    .resolve(
                        self.chain_type,
                        self.chain_id,
                        new_unresolved_addresses_v1.clone(),
                    )
                    .await
                {
                    Ok(p) => p,
                    Err(err) => {
                        tracing::warn!(
                            chain_type = %self.chain_type,
                            chain_id = self.chain_id,
                            "Could not resolve token prices on DefiLlama, continuing cascade: {err:?}",
                        );
                        HashMap::new()
                    }
                }
            },
            async {
                match coingecko_resolver
                    .resolve_pools_onchain(
                        self.chain_type,
                        self.chain_id,
                        new_unresolved_addresses_v1.clone(),
                    )
                    .await
                {
                    Ok(r) => r,
                    Err(err) => {
                        tracing::warn!(
                            chain_type = %self.chain_type,
                            chain_id = self.chain_id,
                            "Could not resolve pools on Coingecko on-chain, continuing cascade: {err:?}",
                        );
                        HashMap::new()
                    }
                }
            },
        );

        let mut new_unresolved_addresses_v4: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v1 {
            let price = coingecko_contract_prices
                .get(&address)
                .or_else(|| coingecko_onchain_prices.get(&address))
                .or_else(|| defillama_resolved_prices.get(&address));
            if let Some(usd_price) = price {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v4.insert(address);
            }
        }

        if new_unresolved_addresses_v4.is_empty() {
            return Ok(resolved);
        }

        // last-chance pricing via Covalent
        let covalent_resolved_prices = match covalent_resolver
            .resolve(
                self.chain_type,
                self.chain_id,
                new_unresolved_addresses_v4.clone(),
            )
            .await
        {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not resolve token prices on Covalent, continuing cascade: {err:?}",
                );
                HashMap::new()
            }
        };

        let mut still_unresolved: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v4 {
            if let Some(usd_price) = covalent_resolved_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                still_unresolved.insert(address);
            }
        }

        // LP fallback: for any address that no upstream stage priced but
        // for which Geckoterminal returned a pool `reserve_in_usd`, derive
        // an LP-token USD price as `reserve_in_usd / humanized(total_supply)`.
        // This handles Uniswap-v2-style pools where the pool address IS the
        // LP token address and no aggregator tracks the LP token directly.
        // Supply + decimals lookups are funnelled through `TokensResolver`,
        // whose own caches make this cheap once the LP token is warm.
        let lp_candidates: HashSet<Address> = still_unresolved
            .iter()
            .filter(|address| {
                pool_reserves_in_usd
                    .get(*address)
                    .and_then(|pool| pool.reserve_in_usd)
                    .is_some()
            })
            .copied()
            .collect();
        if !lp_candidates.is_empty() {
            let (total_supplies, metadata) = futures::try_join!(
                tokens_resolver.resolve_total_supplies(lp_candidates.clone(), chain_adapter_client),
                tokens_resolver.resolve_unpriced(lp_candidates.clone(), chain_adapter_client),
            )?;
            for address in lp_candidates {
                let Some(reserve_in_usd) = pool_reserves_in_usd
                    .get(&address)
                    .and_then(|pool| pool.reserve_in_usd)
                else {
                    continue;
                };
                let Some(total_supply) = total_supplies.get(&address).copied() else {
                    tracing::warn!(
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        %address,
                        "No total supply for LP-priceable token, skipping",
                    );
                    continue;
                };
                let Some(token) = metadata.get(&address) else {
                    tracing::warn!(
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        %address,
                        "No metadata for LP-priceable token, skipping",
                    );
                    continue;
                };
                let humanized_supply = humanize_u256(total_supply, token.decimals as u8).map_err(
                    |cause| ApiError {
                        status: reqwest_middleware::reqwest::StatusCode::INTERNAL_SERVER_ERROR,
                        message: format!(
                            "Could not humanize total supply for LP token {address} on chain with type {} and id {}",
                            self.chain_type, self.chain_id,
                        ),
                        cause: Some(cause),
                    },
                )?;
                if humanized_supply <= 0.0 {
                    tracing::warn!(
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        %address,
                        "Non-positive humanized total supply for LP-priceable token, skipping",
                    );
                    continue;
                }
                let lp_price = reserve_in_usd / humanized_supply;
                resolved.insert(address, lp_price);
                self.cache.insert(address, lp_price).await;
                still_unresolved.remove(&address);
            }
        }

        if !still_unresolved.is_empty() {
            // Exhausted every configured pricing provider with no hit for
            // these addresses. Return a partial map; callers must handle
            // missing entries gracefully (skip per-token instead of failing
            // the whole request).
            let unresolved_list = still_unresolved
                .iter()
                .map(|a| a.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            tracing::warn!(
                chain_type = %self.chain_type,
                chain_id = self.chain_id,
                "No USD price available for {} token(s): [{unresolved_list}]",
                still_unresolved.len(),
            );
        }

        Ok(resolved)
    }
}

#[cfg(test)]
mod test {
    use metrom_chain_adapter_client::ChainAdapterClient;
    use metrom_commons::clients::{
        coingecko::CoingeckoClient, covalent::CovalentPricesClient, defillama::DefiLlamaClient,
    };
    use metrom_commons::types::ByChainTypeAndId;

    use crate::resolvers::tokens::TokensResolver;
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

        let covalent_client =
            CovalentPricesClient::new_with_base_url(mock_server.uri(), "k".into()).unwrap();
        let covalent_resolver =
            CovalentResolver::new(Duration::from_secs(0), covalent_client, HashMap::new());

        let tokens_resolver = TokensResolver::new(
            ChainType::Evm,
            1,
            std::sync::Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
        );
        let chain_adapter_client =
            ChainAdapterClient::new(1, mock_server.uri(), Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(ChainType::Evm, 1, Duration::from_secs(0), base_tokens);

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
                &tokens_resolver,
                &chain_adapter_client,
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

    #[allow(clippy::type_complexity)]
    fn build_resolvers(
        mock_server_uri: String,
        base_tokens: HashMap<Address, String>,
    ) -> (
        CoingeckoResolver,
        DefiLlamaResolver,
        CovalentResolver,
        TokensResolver,
        ChainAdapterClient,
        PricesResolver,
    ) {
        let coingecko_client =
            CoingeckoClient::new_with_base_url(mock_server_uri.clone(), "k".into()).unwrap();
        let defillama_client = DefiLlamaClient::new_with_base_url(mock_server_uri.clone()).unwrap();
        let covalent_client =
            CovalentPricesClient::new_with_base_url(mock_server_uri.clone(), "k".into()).unwrap();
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
        let tokens_resolver = TokensResolver::new(
            ChainType::Evm,
            1,
            std::sync::Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
        );
        let chain_adapter_client =
            ChainAdapterClient::new(1, mock_server_uri, Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(ChainType::Evm, 1, Duration::from_secs(0), base_tokens);
        (
            coingecko_resolver,
            defillama_resolver,
            covalent_resolver,
            tokens_resolver,
            chain_adapter_client,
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
        let dl = DefiLlamaResolver::new(Duration::from_secs(0), defillama_client, HashMap::new());
        let cv = CovalentResolver::new(Duration::from_secs(0), covalent_client, HashMap::new());
        let tk = TokensResolver::new(
            ChainType::Evm,
            1,
            std::sync::Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
        );
        let cac =
            ChainAdapterClient::new(1, mock_server.uri(), Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(ChainType::Evm, 1, Duration::from_secs(0), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver
            .resolve(input, &cg, &dl, &cv, &tk, &cac)
            .await
            .unwrap();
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
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(coingecko_onchain_token_prices_mock(quote_addr, "7.5")),
            )
            .mount(&mock_server)
            .await;

        let (cg, dl, cv, tk, cac, resolver) = build_resolvers(mock_server.uri(), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver
            .resolve(input, &cg, &dl, &cv, &tk, &cac)
            .await
            .unwrap();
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

        let (cg, dl, cv, tk, cac, resolver) = build_resolvers(mock_server.uri(), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver
            .resolve(input, &cg, &dl, &cv, &tk, &cac)
            .await
            .unwrap();
        assert_eq!(resolved.remove(&base_addr).unwrap(), 1.0);
        assert_eq!(resolved.remove(&quote_addr).unwrap(), 3.25);
    }

    #[tokio::test]
    async fn test_partial_map_when_some_sources_miss() {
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

        let (cg, dl, cv, tk, cac, resolver) = build_resolvers(mock_server.uri(), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let resolved = resolver
            .resolve(input, &cg, &dl, &cv, &tk, &cac)
            .await
            .unwrap();
        assert_eq!(
            resolved.get(&base_addr).copied(),
            Some(1.0),
            "base token must be priced"
        );
        assert!(
            !resolved.contains_key(&quote_addr),
            "unpriceable token must be absent from partial map, not error",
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
        let tk = TokensResolver::new(
            ChainType::Evm,
            1,
            std::sync::Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
        );
        let cac =
            ChainAdapterClient::new(1, mock_server.uri(), Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(ChainType::Evm, 1, Duration::from_secs(0), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver
            .resolve(input, &cg, &dl, &cv, &tk, &cac)
            .await
            .unwrap();
        assert_eq!(resolved.remove(&base_addr).unwrap(), 1.0);
        assert_eq!(resolved.remove(&quote_addr).unwrap(), 9.99);
    }
}
