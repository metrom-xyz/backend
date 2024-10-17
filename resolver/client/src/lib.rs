use std::{collections::HashMap, fmt::Debug, num::ParseIntError, time::Duration};

use alloy::primitives::{map::HashSet, Address};
use metrom_commons::clients::get_retryable_http_client;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use thiserror::Error;

// TODO: the following types are also present in the server package,
// consider creating a "commons" package with this function
// so that they can be shared

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResolveTokensQuery {
    pub with_usd_prices: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResolvePoolsQuery {
    pub with_usd_tvls: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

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
pub struct PoolToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Pool {
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub fee: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolWithTvl {
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub usd_tvl: f64,
    pub fee: Option<f64>,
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

    async fn resolve_multiple<'a, I: Serialize + Clone, O: DeserializeOwned, Q: Serialize>(
        &self,
        resource: &'a str,
        selector: HashMap<i32, I>,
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

        convert_map_keys_to_i32(
            self.client
                .post(endpoint)
                .json(&convert_map_keys_to_string(selector))
                .send()
                .await
                .map_err(ResolveError::Network)?
                .json::<HashMap<String, O>>()
                .await
                .map_err(ResolveError::Deserialize)?,
        )
        .map_err(ResolveError::Decode)
    }

    async fn resolve_single<'a, I: Serialize + Debug + Clone, O: DeserializeOwned, Q: Serialize>(
        &self,
        resource: &'a str,
        chain_id: i32,
        selector: I,
        query: Option<Q>,
    ) -> Result<O, ResolveError> {
        let mut filter = HashMap::new();
        filter.insert(chain_id, vec![selector]);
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
                with_usd_prices: true,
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
            token_address,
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
            token_address,
            Some(ResolveTokensQuery {
                with_usd_prices: true,
            }),
        )
        .await?
        .remove(&token_address)
        .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_pools_without_tvl(
        &self,
        pool_addresses_by_chain: HashMap<i32, HashSet<Address>>,
    ) -> Result<HashMap<i32, HashMap<Address, Pool>>, ResolveError> {
        self.resolve_multiple("pools", pool_addresses_by_chain, None::<()>)
            .await
    }

    pub async fn resolve_pools_with_tvl(
        &self,
        pool_addresses_by_chain: HashMap<i32, HashSet<Address>>,
    ) -> Result<HashMap<i32, HashMap<Address, PoolWithTvl>>, ResolveError> {
        self.resolve_multiple(
            "pools",
            pool_addresses_by_chain,
            Some(ResolvePoolsQuery {
                with_usd_tvls: true,
            }),
        )
        .await
    }

    pub async fn resolve_pool_without_tvl(
        &self,
        chain_id: i32,
        pool_address: Address,
    ) -> Result<Pool, ResolveError> {
        self.resolve_single::<_, HashMap<Address, Pool>, ()>("pools", chain_id, pool_address, None)
            .await?
            .remove(&pool_address)
            .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_pool_with_tvl(
        &self,
        chain_id: i32,
        pool_address: Address,
    ) -> Result<PoolWithTvl, ResolveError> {
        self.resolve_single::<_, HashMap<Address, PoolWithTvl>, ResolvePoolsQuery>(
            "pools",
            chain_id,
            pool_address,
            Some(ResolvePoolsQuery {
                with_usd_tvls: true,
            }),
        )
        .await?
        .remove(&pool_address)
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
        self.resolve_single::<_, HashMap<Address, f64>, ()>("prices", chain_id, token_address, None)
            .await?
            .remove(&token_address)
            .ok_or(ResolveError::Missing)
    }

    pub async fn resolve_tvls(
        &self,
        pool_addresses_by_chain: HashMap<i32, HashSet<Address>>,
    ) -> Result<HashMap<i32, HashMap<Address, f64>>, ResolveError> {
        self.resolve_multiple("tvls", pool_addresses_by_chain, None::<()>)
            .await
    }

    pub async fn resolve_tvl(
        &self,
        chain_id: i32,
        pool_address: Address,
    ) -> Result<f64, ResolveError> {
        self.resolve_single::<_, HashMap<Address, f64>, ()>("tvls", chain_id, pool_address, None)
            .await?
            .remove(&pool_address)
            .ok_or(ResolveError::Missing)
    }

    pub async fn get_pools_with_usd_tvl(
        &self,
        chain_id: i32,
        amm: String,
    ) -> Result<HashMap<Address, PoolWithTvl>, ResolveError> {
        self.client
            .get(format!(
                "{}/pools-with-usd-tvls?chainId={}&amm={}",
                self.base_url, chain_id, amm
            ))
            .send()
            .await
            .map_err(ResolveError::Network)?
            .json::<HashMap<Address, PoolWithTvl>>()
            .await
            .map_err(ResolveError::Deserialize)
    }
}

// TODO: this function is also present in the server package,
// consider creating a "commons" package with this function
// so that it can be shared
fn convert_map_keys_to_i32<T>(map: HashMap<String, T>) -> Result<HashMap<i32, T>, ParseIntError> {
    let mut out = HashMap::new();
    for (key, value) in map.into_iter() {
        out.insert(key.parse::<i32>()?, value);
    }
    Ok(out)
}

fn convert_map_keys_to_string<T>(map: HashMap<i32, T>) -> HashMap<String, T> {
    let mut out = HashMap::new();
    for (key, value) in map.into_iter() {
        out.insert(key.to_string(), value);
    }
    out
}
