use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    time::Duration,
};

use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use serde::Deserialize;

use crate::clients::RetryableReqwestClient;
use crate::types::address::Address;

use super::get_retryable_http_client;

const TIMEOUT: Duration = Duration::from_secs(20);
const REQUESTS_PER_SECOND: u32 = 5;

#[derive(Deserialize)]
struct TokenPriceResponse {
    usd: f64,
}

#[derive(Deserialize)]
struct OnchainTokenPriceResponse {
    data: OnchainTokenPriceData,
}

#[derive(Deserialize)]
struct OnchainTokenPriceData {
    attributes: OnchainTokenPriceAttributes,
}

#[derive(Deserialize)]
struct OnchainTokenPriceAttributes {
    token_prices: HashMap<String, Option<String>>,
}

#[derive(Deserialize)]
struct OnchainPoolsResponse {
    data: Vec<OnchainPoolData>,
    #[serde(default)]
    included: Vec<OnchainPoolIncluded>,
}

#[derive(Deserialize)]
struct OnchainPoolData {
    attributes: OnchainPoolAttributes,
    relationships: OnchainPoolRelationships,
}

#[derive(Deserialize)]
struct OnchainPoolAttributes {
    address: String,
    reserve_in_usd: Option<String>,
}

#[derive(Deserialize)]
struct OnchainPoolRelationships {
    base_token: OnchainPoolRelationship,
    quote_token: OnchainPoolRelationship,
    dex: OnchainPoolRelationship,
}

#[derive(Deserialize)]
struct OnchainPoolRelationship {
    data: OnchainPoolRelationshipData,
}

#[derive(Deserialize)]
struct OnchainPoolRelationshipData {
    id: String,
}

#[derive(Deserialize)]
struct OnchainPoolIncluded {
    id: String,
    attributes: OnchainPoolIncludedAttributes,
}

#[derive(Deserialize)]
struct OnchainPoolIncludedAttributes {
    symbol: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OnchainPool {
    pub address: Address,
    pub dex_id: String,
    pub base_token_symbol: Option<String>,
    pub quote_token_symbol: Option<String>,
    pub reserve_in_usd: Option<f64>,
}

#[derive(Deserialize)]
struct OnchainDexesResponse {
    data: Vec<OnchainDexData>,
}

#[derive(Deserialize)]
struct OnchainDexData {
    id: String,
    attributes: OnchainDexAttributes,
}

#[derive(Deserialize)]
struct OnchainDexAttributes {
    name: String,
}

#[derive(Debug, Clone)]
pub struct OnchainDex {
    pub id: String,
    pub name: String,
}

pub struct CoingeckoClient {
    base_url: String,
    api_key: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl CoingeckoClient {
    pub fn new(api_key: String) -> anyhow::Result<Self> {
        Self::new_with_base_url("https://pro-api.coingecko.com/api/v3".into(), api_key)
    }

    pub fn new_with_base_url(base_url: String, api_key: String) -> anyhow::Result<Self> {
        Ok(Self {
            base_url,
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(REQUESTS_PER_SECOND).unwrap(),
            )),
        })
    }

    async fn fetch_prices_inner(&self, url: String) -> anyhow::Result<HashMap<String, f64>> {
        self.rate_limiter.until_ready().await;
        Ok(self
            .client
            .get(url)
            .header("x-cg-pro-api-key", self.api_key.clone())
            .send()
            .await
            .context("Could not get token prices from Coingecko")?
            .json::<HashMap<String, TokenPriceResponse>>()
            .await
            .context("Could not deserialize Coingecko's response")?
            .into_iter()
            .fold(HashMap::new(), |mut map, (id, wrapped_price)| {
                map.insert(id, wrapped_price.usd);
                map
            }))
    }

    pub async fn fetch_prices(&self, ids: HashSet<String>) -> anyhow::Result<HashMap<String, f64>> {
        self.fetch_prices_inner(format!(
            "{}/simple/price?vs_currencies=usd&ids={}",
            self.base_url,
            ids.into_iter().collect::<Vec<String>>().join(",")
        ))
        .await
    }

    pub async fn fetch_token_prices_by_contract(
        &self,
        platform_id: &str,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let csv = addresses
            .into_iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
            .join(",");

        let raw = self
            .fetch_prices_inner(format!(
                "{}/simple/token_price/{}?vs_currencies=usd&contract_addresses={}",
                self.base_url, platform_id, csv
            ))
            .await?;

        let mut out = HashMap::with_capacity(raw.len());
        for (key, price) in raw {
            let address: Address = key
                .parse()
                .with_context(|| format!("Could not parse Coingecko token address key {key}"))?;
            out.insert(address, price);
        }

        Ok(out)
    }

    pub async fn fetch_token_prices_onchain(
        &self,
        network: &str,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        self.rate_limiter.until_ready().await;

        let csv = addresses
            .into_iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
            .join(",");

        let url = format!(
            "{}/onchain/simple/networks/{}/token_price/{}",
            self.base_url, network, csv,
        );

        let raw = self
            .client
            .get(&url)
            .header("x-cg-pro-api-key", self.api_key.clone())
            .send()
            .await
            .with_context(|| format!("Could not GET Coingecko on-chain endpoint {url}"))?;
        let status = raw.status();
        let body = raw
            .text()
            .await
            .with_context(|| format!("Could not read Coingecko on-chain response body for {url}"))?;
        let response: OnchainTokenPriceResponse = serde_json::from_str(&body)
            .with_context(|| {
                format!(
                    "Could not deserialize Coingecko on-chain response (status {status}, url {url}): body = {}",
                    crate::clients::truncate_for_log(&body, 2048)
                )
            })?;

        let mut out = HashMap::with_capacity(response.data.attributes.token_prices.len());
        for (key, price) in response.data.attributes.token_prices {
            let Some(price_str) = price else { continue };
            let address: Address = key
                .parse()
                .with_context(|| format!("Could not parse Coingecko on-chain address key {key}"))?;
            let price: f64 = price_str
                .parse()
                .with_context(|| format!("Could not parse Coingecko on-chain price {price_str}"))?;
            out.insert(address, price);
        }

        Ok(out)
    }

    pub async fn fetch_pools_onchain(
        &self,
        network: &str,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, OnchainPool>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        self.rate_limiter.until_ready().await;

        let csv = addresses
            .into_iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
            .join(",");

        let url = format!(
            "{}/onchain/networks/{}/pools/multi/{}?include=base_token,quote_token",
            self.base_url, network, csv,
        );

        let raw = self
            .client
            .get(&url)
            .header("x-cg-pro-api-key", self.api_key.clone())
            .send()
            .await
            .with_context(|| format!("Could not GET Coingecko on-chain pools endpoint {url}"))?;
        let status = raw.status();
        let body = raw.text().await.with_context(|| {
            format!("Could not read Coingecko on-chain pools response body for {url}")
        })?;
        let response: OnchainPoolsResponse = serde_json::from_str(&body).with_context(|| {
            format!(
                "Could not deserialize Coingecko on-chain pools response (status {status}, url {url}): body = {}",
                crate::clients::truncate_for_log(&body, 2048)
            )
        })?;

        let mut symbols_by_id: HashMap<String, String> =
            HashMap::with_capacity(response.included.len());
        for included in response.included {
            if let Some(symbol) = included.attributes.symbol {
                symbols_by_id.insert(included.id, symbol);
            }
        }

        let mut out = HashMap::with_capacity(response.data.len());
        for pool in response.data {
            let address: Address = pool.attributes.address.parse().with_context(|| {
                format!(
                    "Could not parse Coingecko on-chain pool address {}",
                    pool.attributes.address
                )
            })?;
            let reserve_in_usd = pool
                .attributes
                .reserve_in_usd
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok());
            out.insert(
                address,
                OnchainPool {
                    address,
                    dex_id: pool.relationships.dex.data.id,
                    base_token_symbol: symbols_by_id
                        .get(&pool.relationships.base_token.data.id)
                        .cloned(),
                    quote_token_symbol: symbols_by_id
                        .get(&pool.relationships.quote_token.data.id)
                        .cloned(),
                    reserve_in_usd,
                },
            );
        }

        Ok(out)
    }

    pub async fn fetch_dexes_onchain(&self, network: &str) -> anyhow::Result<Vec<OnchainDex>> {
        self.rate_limiter.until_ready().await;

        let mut out = Vec::new();
        let mut page: u32 = 1;
        loop {
            let url = format!(
                "{}/onchain/networks/{}/dexes?page={}",
                self.base_url, network, page,
            );

            let raw = self
                .client
                .get(&url)
                .header("x-cg-pro-api-key", self.api_key.clone())
                .send()
                .await
                .with_context(|| format!("Could not GET Coingecko on-chain dexes endpoint {url}"))?;
            let status = raw.status();
            let body = raw.text().await.with_context(|| {
                format!("Could not read Coingecko on-chain dexes response body for {url}")
            })?;
            let response: OnchainDexesResponse =
                serde_json::from_str(&body).with_context(|| {
                    format!(
                        "Could not deserialize Coingecko on-chain dexes response (status {status}, url {url}): body = {}",
                        crate::clients::truncate_for_log(&body, 2048)
                    )
                })?;

            if response.data.is_empty() {
                break;
            }

            for dex in response.data {
                out.push(OnchainDex {
                    id: dex.id,
                    name: dex.attributes.name,
                });
            }

            page += 1;
            self.rate_limiter.until_ready().await;
        }

        Ok(out)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    // Live opt-in test against real Coingecko on-chain API.
    // Run with: COINGECKO_API_KEY=<key> cargo test -p metrom-commons --lib live_ -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_fetch_token_price_onchain_on_base_and_megaeth() {
        let api_key = match std::env::var("COINGECKO_API_KEY") {
            Ok(key) => key,
            Err(_) => {
                println!("COINGECKO_API_KEY not set; skipping live test");
                return;
            }
        };

        let client = CoingeckoClient::new(api_key).unwrap();
        let asset: Address = "0xc338D75F175EA57777Ddc3b933bBFa0C1344ad24"
            .parse()
            .unwrap();

        let mut input = HashSet::new();
        input.insert(asset);

        for network in &["base", "megaeth"] {
            match client.fetch_token_prices_onchain(network, input.clone()).await {
                Ok(prices) => println!("{network}: {prices:?}"),
                Err(err) => {
                    println!("{network}: ERROR");
                    for (i, cause) in err.chain().enumerate() {
                        println!("  [{i}] {cause}");
                    }
                }
            }
        }
    }
}
