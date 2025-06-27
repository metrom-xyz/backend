use std::{
    collections::{HashMap, HashSet},
    fmt::Debug,
    num::ParseIntError,
    time::Duration,
};

use alloy::primitives::{Address, U256};
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::get_retryable_http_client,
    types::{
        amm::Amm, amm_pool_id::AmmPoolId, amm_pool_liquidity_type::AmmPoolLiquidityType, LightBlock,
    },
};
use metrom_resolver_commons::{ResolveAmmPoolsQuery, ResolveTokensQuery};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use thiserror::Error;

// reexport this stuff
pub use metrom_resolver_commons::{
    AmmPool, GmxV1Collateral, LiquityV2Collateral, Token, TokenWithAddress,
};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PricedToken {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvl {
    pub dex: String,
    pub amm: Amm,
    pub liquidity_type: AmmPoolLiquidityType,
    pub tokens: Vec<TokenWithAddress>,
    pub usd_tvl: f64,
    pub fee: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvlAndLiquidity {
    pub dex: String,
    pub amm: Amm,
    pub liquidity_type: AmmPoolLiquidityType,
    pub liquidity: U256,
    pub tokens: Vec<TokenWithAddress>,
    pub usd_tvl: f64,
    pub fee: Option<f64>,
}

trait Selector: Serialize {
    fn is_empty(&self) -> bool;
}

impl<K: Serialize, V: Serialize> Selector for HashMap<K, V> {
    fn is_empty(&self) -> bool {
        self.is_empty()
    }
}

impl<T: Serialize> Selector for HashSet<T> {
    fn is_empty(&self) -> bool {
        self.is_empty()
    }
}

#[derive(Error, Debug)]
pub enum ResolveError {
    #[error("An error occurred while serializing the query string")]
    SerializeQuery(#[source] serde_qs::Error),
    #[error("An error occurred sending the resolve tokens request")]
    Network(#[source] reqwest_middleware::Error),
    #[error("Could not deserialize the given response")]
    Deserialize(#[source] reqwest::Error),
    #[error("Could not decode the given response")]
    Decode(#[source] ParseIntError),
    #[error("Could not find any searched item in response")]
    Missing,
}

pub struct ResolverClient {
    base_url: String,
    client: reqwest_middleware::ClientWithMiddleware,
}

impl ResolverClient {
    pub fn new(url: String, timeout: Duration) -> Result<Self, reqwest::Error> {
        Ok(Self {
            base_url: format!("{url}/v1/resolvers"),
            client: get_retryable_http_client(timeout)?,
        })
    }

    async fn resolve_multiple<S: Selector, O: DeserializeOwned, Q: Serialize>(
        &self,
        resource: &str,
        selector: S,
        query: Option<Q>,
    ) -> Result<HashMap<i32, O>, ResolveError> {
        if selector.is_empty() {
            return Ok(HashMap::new());
        }

        let mut endpoint = format!("{}/{}", self.base_url, resource);
        if let Some(query) = query {
            endpoint.push('?');
            endpoint.push_str(&serde_qs::to_string(&query).map_err(ResolveError::SerializeQuery)?);
        }

        self.client
            .post(endpoint)
            .json(&selector)
            .send()
            .await
            .map_err(ResolveError::Network)?
            .json::<HashMap<i32, O>>()
            .await
            .map_err(ResolveError::Deserialize)
    }

    async fn resolve_single<I: Serialize + Debug + Clone, O: DeserializeOwned, Q: Serialize>(
        &self,
        resource: &str,
        chain_id: i32,
        selector: I,
        query: Option<Q>,
    ) -> Result<O, ResolveError> {
        let mut filter = HashMap::new();
        filter.insert(chain_id, selector);
        self.resolve_multiple(resource, filter, query)
            .await?
            .remove(&chain_id)
            .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_unpriced_tokens(
        &self,
        token_addresses_by_chain: HashMap<i32, HashSet<Address>>,
    ) -> Result<HashMap<i32, HashMap<Address, Token>>, ResolveError> {
        self.resolve_multiple("tokens", token_addresses_by_chain, None::<()>)
            .await
    }

    pub async fn resolve_priced_tokens(
        &self,
        token_addresses_by_chain: HashMap<i32, HashSet<Address>>,
    ) -> Result<HashMap<i32, HashMap<Address, PricedToken>>, ResolveError> {
        self.resolve_multiple(
            "tokens",
            token_addresses_by_chain,
            Some(ResolveTokensQuery {
                with_usd_prices: Some(true),
            }),
        )
        .await
    }

    pub async fn resolve_unpriced_token(
        &self,
        chain_id: i32,
        token_address: Address,
    ) -> Result<Token, ResolveError> {
        self.resolve_single::<_, HashMap<Address, Token>, _>(
            "tokens",
            chain_id,
            vec![token_address],
            None::<()>,
        )
        .await?
        .remove(&token_address)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_priced_token(
        &self,
        chain_id: i32,
        token_address: Address,
    ) -> Result<PricedToken, ResolveError> {
        self.resolve_single::<_, HashMap<Address, PricedToken>, _>(
            "tokens",
            chain_id,
            vec![token_address],
            Some(ResolveTokensQuery {
                with_usd_prices: Some(true),
            }),
        )
        .await?
        .remove(&token_address)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_amm_pools_without_tvl(
        &self,
        pool_ids_by_chain: HashMap<i32, HashSet<AmmPoolId>>,
    ) -> Result<HashMap<i32, HashMap<AmmPoolId, AmmPool>>, ResolveError> {
        self.resolve_multiple("amms/pools", pool_ids_by_chain, None::<()>)
            .await
    }

    pub async fn resolve_amm_pools_with_tvl(
        &self,
        pool_ids_by_chain: HashMap<i32, HashSet<AmmPoolId>>,
    ) -> Result<HashMap<i32, HashMap<AmmPoolId, AmmPoolWithTvl>>, ResolveError> {
        self.resolve_multiple(
            "amms/pools",
            pool_ids_by_chain,
            Some(ResolveAmmPoolsQuery {
                with_usd_tvls: Some(true),
                with_liquidity: Some(false),
            }),
        )
        .await
    }

    pub async fn resolve_amm_pools_with_tvl_and_liquidity(
        &self,
        pool_ids_by_chain: HashMap<i32, HashSet<AmmPoolId>>,
    ) -> Result<HashMap<i32, HashMap<AmmPoolId, AmmPoolWithTvlAndLiquidity>>, ResolveError> {
        self.resolve_multiple(
            "amms/pools",
            pool_ids_by_chain,
            Some(ResolveAmmPoolsQuery {
                with_usd_tvls: Some(true),
                with_liquidity: Some(true),
            }),
        )
        .await
    }

    pub async fn resolve_amm_pool_without_tvl(
        &self,
        chain_id: i32,
        pool_id: AmmPoolId,
    ) -> Result<AmmPool, ResolveError> {
        self.resolve_single::<_, HashMap<AmmPoolId, AmmPool>, ()>(
            "amms/pools",
            chain_id,
            vec![pool_id],
            None,
        )
        .await?
        .remove(&pool_id)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_amm_pool_with_tvl(
        &self,
        chain_id: i32,
        pool_id: AmmPoolId,
    ) -> Result<AmmPoolWithTvl, ResolveError> {
        self.resolve_single::<_, HashMap<AmmPoolId, AmmPoolWithTvl>, ResolveAmmPoolsQuery>(
            "amms/pools",
            chain_id,
            vec![pool_id],
            Some(ResolveAmmPoolsQuery {
                with_usd_tvls: Some(true),
                with_liquidity: None,
            }),
        )
        .await?
        .remove(&pool_id)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_amm_pool_with_tvl_and_liquidity(
        &self,
        chain_id: i32,
        pool_id: AmmPoolId,
    ) -> Result<AmmPoolWithTvlAndLiquidity, ResolveError> {
        self.resolve_single::<_, HashMap<AmmPoolId, AmmPoolWithTvlAndLiquidity>, ResolveAmmPoolsQuery>(
            "amms/pools",
            chain_id,
            vec![pool_id],
            Some(ResolveAmmPoolsQuery {
                with_usd_tvls: Some(true),
                with_liquidity: Some(true),
            }),
        )
        .await?
        .remove(&pool_id)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_prices(
        &self,
        token_addresses_by_chain: HashMap<i32, HashSet<Address>>,
    ) -> Result<HashMap<i32, HashMap<Address, f64>>, ResolveError> {
        self.resolve_multiple("prices", token_addresses_by_chain, None::<()>)
            .await
    }

    pub async fn resolve_price(
        &self,
        chain_id: i32,
        token_address: Address,
    ) -> Result<f64, ResolveError> {
        self.resolve_single::<_, HashMap<Address, f64>, ()>(
            "prices",
            chain_id,
            vec![token_address],
            None,
        )
        .await?
        .remove(&token_address)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_amm_pool_tvls(
        &self,
        pool_ids_by_chain: HashMap<i32, HashSet<AmmPoolId>>,
    ) -> Result<HashMap<i32, HashMap<AmmPoolId, f64>>, ResolveError> {
        self.resolve_multiple("amms/tvls", pool_ids_by_chain, None::<()>)
            .await
    }

    pub async fn resolve_amm_pool_tvl(
        &self,
        chain_id: i32,
        pool_id: AmmPoolId,
    ) -> Result<f64, ResolveError> {
        self.resolve_single::<_, HashMap<AmmPoolId, f64>, ()>(
            "amms/tvls",
            chain_id,
            vec![pool_id],
            None,
        )
        .await?
        .remove(&pool_id)
        .ok_or(ResolveError::Missing)
    }

    pub async fn get_amm_pools_with_usd_tvl_and_liquidity(
        &self,
        chain_id: i32,
        dex: String,
    ) -> Result<HashMap<AmmPoolId, AmmPoolWithTvlAndLiquidity>, ResolveError> {
        self.client
            .get(format!(
                "{}/amms/pools-with-usd-tvls/{}/{}",
                self.base_url, chain_id, dex
            ))
            .send()
            .await
            .map_err(ResolveError::Network)?
            .json::<HashMap<AmmPoolId, AmmPoolWithTvlAndLiquidity>>()
            .await
            .map_err(ResolveError::Deserialize)
    }

    pub async fn resolve_amm_pool_liquidities_by_addresses(
        &self,
        addresses_by_pool_id_and_chains: HashMap<i32, HashMap<AmmPoolId, HashSet<Address>>>,
    ) -> Result<HashMap<i32, HashMap<AmmPoolId, HashMap<Address, U256>>>, ResolveError> {
        self.resolve_multiple(
            "amms/liquidities-by-addresses",
            addresses_by_pool_id_and_chains,
            None::<()>,
        )
        .await
    }

    pub async fn resolve_amm_pool_liquidity_by_addresses(
        &self,
        chain_id: i32,
        pool_id: AmmPoolId,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, U256>, ResolveError> {
        let mut selector = HashMap::new();
        selector.insert(pool_id, addresses);

        self.resolve_single::<_, HashMap<AmmPoolId, HashMap<Address, U256>>, ()>(
            "amms/liquidities-by-addresses",
            chain_id,
            selector,
            None,
        )
        .await?
        .remove(&pool_id)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_all_liquity_v2_collaterals_in_chain(
        &self,
        chain_id: i32,
        brands: HashSet<String>,
    ) -> Result<HashMap<String, HashMap<Address, LiquityV2Collateral>>, ResolveError> {
        let mut selector: HashMap<String, HashSet<Address>> = HashMap::new();
        for brand in brands.into_iter() {
            selector.insert(brand, HashSet::new());
        }

        self.resolve_single::<_, HashMap<String, HashMap<Address, LiquityV2Collateral>>, ()>(
            "liquity-v2/collaterals",
            chain_id,
            selector,
            None::<()>,
        )
        .await
    }

    pub async fn resolve_all_liquity_v2_collaterals_in_chain_for_brand(
        &self,
        chain_id: i32,
        brand: String,
    ) -> Result<HashMap<Address, LiquityV2Collateral>, ResolveError> {
        let mut selector: HashMap<String, HashSet<Address>> = HashMap::new();
        selector.insert(brand.clone(), HashSet::new());

        self.resolve_single::<_, HashMap<String, HashMap<Address, LiquityV2Collateral>>, ()>(
            "liquity-v2/collaterals",
            chain_id,
            selector,
            None::<()>,
        )
        .await?
        .remove(&brand)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_liquity_v2_collaterals_in_chain_for_brand(
        &self,
        chain_id: i32,
        brand: String,
        collaterals: HashSet<Address>,
    ) -> Result<HashMap<Address, LiquityV2Collateral>, ResolveError> {
        let mut brands: HashMap<String, HashSet<Address>> = HashMap::new();
        brands.insert(brand.clone(), collaterals);

        self.resolve_single::<_, HashMap<String, HashMap<Address, LiquityV2Collateral>>, ()>(
            "liquity-v2/collaterals",
            chain_id,
            brands,
            None::<()>,
        )
        .await?
        .remove(&brand)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_all_liquity_v2_collaterals(
        &self,
        brands_by_chain: HashMap<i32, HashSet<String>>,
    ) -> Result<HashMap<i32, HashMap<String, HashMap<Address, LiquityV2Collateral>>>, ResolveError>
    {
        let mut selector: HashMap<i32, HashMap<String, HashSet<Address>>> = HashMap::new();
        for (chain_id, brands) in brands_by_chain.into_iter() {
            for brand in brands.into_iter() {
                selector
                    .entry(chain_id)
                    .or_default()
                    .insert(brand, HashSet::new());
            }
        }

        self.resolve_multiple("liquity-v2/collaterals", selector, None::<()>)
            .await
    }

    pub async fn resolve_liquity_v2_collaterals(
        &self,
        brands_by_chain: HashMap<i32, HashMap<String, HashSet<Address>>>,
    ) -> Result<HashMap<i32, HashMap<String, HashMap<Address, LiquityV2Collateral>>>, ResolveError>
    {
        let mut selector: HashMap<i32, HashMap<String, HashSet<Address>>> = HashMap::new();
        for (chain_id, brands) in brands_by_chain.into_iter() {
            for (brand, collaterals) in brands.into_iter() {
                selector
                    .entry(chain_id)
                    .or_default()
                    .insert(brand, collaterals);
            }
        }

        self.resolve_multiple("liquity-v2/collaterals", selector, None::<()>)
            .await
    }

    pub async fn resolve_all_gmx_v1_collaterals_in_chain(
        &self,
        chain_id: i32,
        brands: HashSet<String>,
    ) -> Result<HashMap<String, HashMap<Address, GmxV1Collateral>>, ResolveError> {
        let mut selector: HashMap<String, HashSet<Address>> = HashMap::new();
        for brand in brands.into_iter() {
            selector.insert(brand, HashSet::new());
        }

        self.resolve_single::<_, HashMap<String, HashMap<Address, GmxV1Collateral>>, ()>(
            "gmx-v1/collaterals",
            chain_id,
            selector,
            None::<()>,
        )
        .await
    }

    pub async fn resolve_all_gmx_v1_collaterals_in_chain_for_brand(
        &self,
        chain_id: i32,
        brand: String,
    ) -> Result<HashMap<Address, GmxV1Collateral>, ResolveError> {
        let mut selector: HashMap<String, HashSet<Address>> = HashMap::new();
        selector.insert(brand.clone(), HashSet::new());

        self.resolve_single::<_, HashMap<String, HashMap<Address, GmxV1Collateral>>, ()>(
            "gmx-v1/collaterals",
            chain_id,
            selector,
            None::<()>,
        )
        .await?
        .remove(&brand)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_gmx_v1_collaterals_in_chain_for_brand(
        &self,
        chain_id: i32,
        brand: String,
        collaterals: HashSet<Address>,
    ) -> Result<HashMap<Address, GmxV1Collateral>, ResolveError> {
        let mut brands: HashMap<String, HashSet<Address>> = HashMap::new();
        brands.insert(brand.clone(), collaterals);

        self.resolve_single::<_, HashMap<String, HashMap<Address, GmxV1Collateral>>, ()>(
            "gmx-v1/collaterals",
            chain_id,
            brands,
            None::<()>,
        )
        .await?
        .remove(&brand)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_all_gmx_v1_collaterals(
        &self,
        brands_by_chain: HashMap<i32, HashSet<String>>,
    ) -> Result<HashMap<i32, HashMap<String, HashMap<Address, GmxV1Collateral>>>, ResolveError>
    {
        let mut selector: HashMap<i32, HashMap<String, HashSet<Address>>> = HashMap::new();
        for (chain_id, brands) in brands_by_chain.into_iter() {
            for brand in brands.into_iter() {
                selector
                    .entry(chain_id)
                    .or_default()
                    .insert(brand, HashSet::new());
            }
        }

        self.resolve_multiple("gmx-v1/collaterals", selector, None::<()>)
            .await
    }

    pub async fn resolve_gmx_v1_collaterals(
        &self,
        brands_by_chain: HashMap<i32, HashMap<String, HashSet<Address>>>,
    ) -> Result<HashMap<i32, HashMap<String, HashMap<Address, GmxV1Collateral>>>, ResolveError>
    {
        let mut selector: HashMap<i32, HashMap<String, HashSet<Address>>> = HashMap::new();
        for (chain_id, brands) in brands_by_chain.into_iter() {
            for (brand, collaterals) in brands.into_iter() {
                selector
                    .entry(chain_id)
                    .or_default()
                    .insert(brand, collaterals);
            }
        }

        self.resolve_multiple("gmx-v1/collaterals", selector, None::<()>)
            .await
    }

    pub async fn resolve_latest_safe_block(
        &self,
        chain_id: i32,
    ) -> Result<LightBlock, ResolveError> {
        self.client
            .get(format!("{}/blocks/{}/latest-safe", self.base_url, chain_id))
            .send()
            .await
            .map_err(ResolveError::Network)?
            .json::<LightBlock>()
            .await
            .map_err(ResolveError::Deserialize)
    }

    pub async fn resolve_block_at(
        &self,
        chain_id: i32,
        timestamp: NaiveDateTime,
    ) -> Result<LightBlock, ResolveError> {
        self.client
            .get(format!(
                "{}/blocks/{}/{}",
                self.base_url,
                chain_id,
                timestamp.and_utc().timestamp()
            ))
            .send()
            .await
            .map_err(ResolveError::Network)?
            .json::<LightBlock>()
            .await
            .map_err(ResolveError::Deserialize)
    }
}

#[cfg(test)]
mod test {
    use serde_json::json;
    use wiremock::{
        matchers::{body_json, method},
        Mock, MockServer, ResponseTemplate,
    };

    use super::*;

    #[tokio::test]
    async fn test_resolve_multiple_serde() {
        let mock_server = MockServer::start().await;

        Mock::given(method("POST"))
            .and(body_json(json!({
                "17000": ["0x0000000000000000000000000000000000000001"]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!(
                {
                    "17000": {
                        "0x0000000000000000000000000000000000000001": {
                            "decimals": 18,
                            "name": "Mocked",
                            "symbol": "MCKD"
                        }
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let client = ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap();
        let resolved_token = client
            .resolve_unpriced_token(
                17000,
                "0x0000000000000000000000000000000000000001"
                    .parse::<Address>()
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resolved_token.decimals, 18);
        assert_eq!(resolved_token.name, "Mocked");
        assert_eq!(resolved_token.symbol, "MCKD");
    }
}
