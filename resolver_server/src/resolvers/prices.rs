use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::clients::coingecko::OnchainPool;
use metrom_commons::http::ApiError;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_commons::utils::humanize_u256;
use moka::future::Cache;

use crate::resolvers::{
    coingecko::CoingeckoResolver, covalent::CovalentResolver, defillama::DefiLlamaResolver,
    dexscreener::DexScreenerResolver, tokens::TokensResolver,
};

pub struct PricesResolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<Address, f64>,
    base_tokens: HashMap<Address, String>,
    coingecko: Arc<CoingeckoResolver>,
    defillama: Arc<DefiLlamaResolver>,
    covalent: Arc<CovalentResolver>,
    dexscreener: Arc<DexScreenerResolver>,
}

impl PricesResolver {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        cache_ttl: Duration,
        base_tokens: HashMap<Address, String>,
        coingecko: Arc<CoingeckoResolver>,
        defillama: Arc<DefiLlamaResolver>,
        covalent: Arc<CovalentResolver>,
        dexscreener: Arc<DexScreenerResolver>,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(cache_ttl)
                .build(),
            base_tokens,
            coingecko,
            defillama,
            covalent,
            dexscreener,
        }
    }

    /// Probe the configured pricing-data providers (Geckoterminal first,
    /// DexScreener for whatever is still unknown) for AMM pool info
    /// keyed by pool address. Used by `TokensResolver` for LP token
    /// classification and re-used by the LP pricing fallback below.
    pub async fn resolve_pools(
        &self,
        addresses: HashSet<Address>,
    ) -> HashMap<Address, OnchainPool> {
        if addresses.is_empty() {
            return HashMap::new();
        }

        let mut pools = match self
            .coingecko
            .resolve_pools_onchain(self.chain_type, self.chain_id, addresses.clone())
            .await
        {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not resolve pools on Coingecko on-chain, falling back to DexScreener: {err:?}",
                );
                HashMap::new()
            }
        };

        let remaining: HashSet<Address> = addresses
            .into_iter()
            .filter(|address| !pools.contains_key(address))
            .collect();
        if remaining.is_empty() {
            return pools;
        }

        match self
            .dexscreener
            .resolve_pools(self.chain_type, self.chain_id, remaining)
            .await
        {
            Ok(ds_pools) => {
                for (address, ds_pool) in ds_pools {
                    pools.entry(address).or_insert(OnchainPool {
                        address: ds_pool.address,
                        dex_id: ds_pool.dex_id,
                        base_token_address: ds_pool.base_token_address,
                        base_token_symbol: ds_pool.base_token_symbol,
                        quote_token_address: ds_pool.quote_token_address,
                        quote_token_symbol: ds_pool.quote_token_symbol,
                        reserve_in_usd: ds_pool.reserve_in_usd,
                    });
                }
            }
            Err(err) => {
                tracing::warn!(
                    chain_type = %self.chain_type,
                    chain_id = self.chain_id,
                    "Could not resolve pools on DexScreener, skipping pool resolution for the remaining addresses: {err:?}",
                );
            }
        }

        pools
    }

    pub async fn resolve_base_token_usd_prices(&self) -> HashMap<Address, f64> {
        let coingecko_resolver = self.coingecko.as_ref();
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

        let base_token_usd_prices = self.resolve_base_token_usd_prices().await;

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

        // Fire Coingecko-by-contract, Coingecko-on-chain, DefiLlama and
        // the combined pools probe in parallel against the full
        // unresolved set. Each token-price provider answers
        // independently; we merge with a priority order (CG-contract >
        // CG-onchain > DefiLlama) so curated sources win when more than
        // one provider has a price for the same address. DexScreener is
        // *not* in this parallel batch — its 60 rpm cap would bottleneck
        // the wall-clock to ~1 RPS regardless of the other providers'
        // speed, so it is consulted sequentially below only for
        // addresses no other token-price provider could resolve. The
        // pools probe feeds the LP fallback stage further down and is
        // only consumed for addresses no other stage priced.
        let (
            coingecko_contract_prices,
            coingecko_onchain_prices,
            defillama_resolved_prices,
            pools,
        ) = futures::join!(
            async {
                match self
                    .coingecko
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
                match self
                    .coingecko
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
                match self
                    .defillama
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
            self.resolve_pools(new_unresolved_addresses_v1.clone()),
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

        // DexScreener fallback for addresses still unresolved after the
        // parallel batch. Runs sequentially so its low rate limit doesn't
        // block the faster providers above.
        let dexscreener_token_prices = match self
            .dexscreener
            .resolve_token_prices(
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
                    "Could not resolve token prices on DexScreener, continuing cascade: {err:?}",
                );
                HashMap::new()
            }
        };

        let mut new_unresolved_addresses_v5: HashSet<Address> = HashSet::new();
        for address in new_unresolved_addresses_v4 {
            if let Some(usd_price) = dexscreener_token_prices.get(&address) {
                resolved.insert(address, *usd_price);
                self.cache.insert(address, *usd_price).await;
            } else {
                new_unresolved_addresses_v5.insert(address);
            }
        }

        if new_unresolved_addresses_v5.is_empty() {
            return Ok(resolved);
        }

        // last-chance pricing via Covalent
        let covalent_resolved_prices = match self
            .covalent
            .resolve(
                self.chain_type,
                self.chain_id,
                new_unresolved_addresses_v5.clone(),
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
        for address in new_unresolved_addresses_v5 {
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
                pools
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
                let Some(reserve_in_usd) =
                    pools.get(&address).and_then(|pool| pool.reserve_in_usd)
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
        dexscreener::DexScreenerClient,
    };
    use metrom_commons::types::ByChainTypeAndId;

    use crate::resolvers::{
        covalent::CovalentResolver, defillama::DefiLlamaResolver,
        dexscreener::DexScreenerResolver, tokens::TokensResolver,
    };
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

        let coingecko_resolver = Arc::new(CoingeckoResolver::new(
            Duration::from_secs(0),
            base_token_coingecko_ids,
            HashMap::new(),
            HashMap::new(),
            coingecko_client,
        ));

        let defillama_resolver = Arc::new(DefiLlamaResolver::new(
            Duration::from_secs(0),
            defillama_client,
            HashMap::new(),
        ));

        let covalent_client =
            CovalentPricesClient::new_with_base_url(mock_server.uri(), "k".into()).unwrap();
        let covalent_resolver = Arc::new(CovalentResolver::new(
            Duration::from_secs(0),
            covalent_client,
            HashMap::new(),
        ));

        let dexscreener_client =
            DexScreenerClient::new_with_base_url(mock_server.uri()).unwrap();
        let dexscreener_resolver = Arc::new(DexScreenerResolver::new(
            Duration::from_secs(0),
            HashMap::new(),
            dexscreener_client,
        ));

        let tokens_resolver = TokensResolver::new(
            ChainType::Evm,
            1,
            Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            HashMap::new(),
        );
        let chain_adapter_client =
            ChainAdapterClient::new(1, mock_server.uri(), Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            coingecko_resolver,
            defillama_resolver,
            covalent_resolver,
            dexscreener_resolver,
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
            .resolve(base_token_addresses, &tokens_resolver, &chain_adapter_client)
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
    ) -> (TokensResolver, ChainAdapterClient, PricesResolver) {
        let coingecko_client =
            CoingeckoClient::new_with_base_url(mock_server_uri.clone(), "k".into()).unwrap();
        let defillama_client = DefiLlamaClient::new_with_base_url(mock_server_uri.clone()).unwrap();
        let covalent_client =
            CovalentPricesClient::new_with_base_url(mock_server_uri.clone(), "k".into()).unwrap();
        let dexscreener_client =
            DexScreenerClient::new_with_base_url(mock_server_uri.clone()).unwrap();
        let coingecko_resolver = Arc::new(CoingeckoResolver::new(
            Duration::from_secs(0),
            base_tokens.values().cloned().collect(),
            HashMap::new(),
            platform_ids(ChainType::Evm, 1, "eth"),
            coingecko_client,
        ));
        let defillama_resolver = Arc::new(DefiLlamaResolver::new(
            Duration::from_secs(0),
            defillama_client,
            defillama_chain_ids(ChainType::Evm, 1, "ethereum"),
        ));
        let covalent_resolver = Arc::new(CovalentResolver::new(
            Duration::from_secs(0),
            covalent_client,
            HashMap::new(),
        ));
        let dexscreener_resolver = Arc::new(DexScreenerResolver::new(
            Duration::from_secs(0),
            HashMap::new(),
            dexscreener_client,
        ));
        let tokens_resolver = TokensResolver::new(
            ChainType::Evm,
            1,
            Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            HashMap::new(),
        );
        let chain_adapter_client =
            ChainAdapterClient::new(1, mock_server_uri, Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            coingecko_resolver,
            defillama_resolver,
            covalent_resolver,
            dexscreener_resolver,
        );
        (tokens_resolver, chain_adapter_client, resolver)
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
        let dexscreener_client =
            DexScreenerClient::new_with_base_url(mock_server.uri()).unwrap();
        let cg = Arc::new(CoingeckoResolver::new(
            Duration::from_secs(0),
            base_tokens.values().cloned().collect(),
            platform_ids(ChainType::Evm, 1, "ethereum"),
            HashMap::new(),
            coingecko_client,
        ));
        let dl = Arc::new(DefiLlamaResolver::new(
            Duration::from_secs(0),
            defillama_client,
            HashMap::new(),
        ));
        let cv = Arc::new(CovalentResolver::new(
            Duration::from_secs(0),
            covalent_client,
            HashMap::new(),
        ));
        let ds = Arc::new(DexScreenerResolver::new(
            Duration::from_secs(0),
            HashMap::new(),
            dexscreener_client,
        ));
        let tk = TokensResolver::new(
            ChainType::Evm,
            1,
            Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            HashMap::new(),
        );
        let cac = ChainAdapterClient::new(1, mock_server.uri(), Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            cg,
            dl,
            cv,
            ds,
        );

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver.resolve(input, &tk, &cac).await.unwrap();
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

        let (tk, cac, resolver) = build_resolvers(mock_server.uri(), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver
            .resolve(input, &tk, &cac)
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

        let (tk, cac, resolver) = build_resolvers(mock_server.uri(), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver
            .resolve(input, &tk, &cac)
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

        let (tk, cac, resolver) = build_resolvers(mock_server.uri(), base_tokens);

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let resolved = resolver
            .resolve(input, &tk, &cac)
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
        let dexscreener_client =
            DexScreenerClient::new_with_base_url(mock_server.uri()).unwrap();
        let cg = Arc::new(CoingeckoResolver::new(
            Duration::from_secs(0),
            base_tokens.values().cloned().collect(),
            HashMap::new(),
            platform_ids(ChainType::Evm, 1, "eth"),
            coingecko_client,
        ));
        let dl = Arc::new(DefiLlamaResolver::new(
            Duration::from_secs(0),
            defillama_client,
            defillama_chain_ids(ChainType::Evm, 1, "ethereum"),
        ));
        let cv = Arc::new(CovalentResolver::new(
            Duration::from_secs(0),
            covalent_client,
            defillama_chain_ids(ChainType::Evm, 1, "eth-mainnet"),
        ));
        let ds = Arc::new(DexScreenerResolver::new(
            Duration::from_secs(0),
            HashMap::new(),
            dexscreener_client,
        ));
        let tk = TokensResolver::new(
            ChainType::Evm,
            1,
            Arc::new(crate::db::Db::test_stub()),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            Duration::from_secs(0),
            HashMap::new(),
        );
        let cac = ChainAdapterClient::new(1, mock_server.uri(), Duration::from_secs(1)).unwrap();
        let resolver = PricesResolver::new(
            ChainType::Evm,
            1,
            Duration::from_secs(0),
            base_tokens,
            cg,
            dl,
            cv,
            ds,
        );

        let mut input = HashSet::new();
        input.insert(base_addr);
        input.insert(quote_addr);

        let mut resolved = resolver
            .resolve(input, &tk, &cac)
            .await
            .unwrap();
        assert_eq!(resolved.remove(&base_addr).unwrap(), 1.0);
        assert_eq!(resolved.remove(&quote_addr).unwrap(), 9.99);
    }
}
