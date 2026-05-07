use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    time::Duration,
};

use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use serde::Deserialize;

use crate::{clients::RetryableReqwestClient, types::address::Address};

use super::get_retryable_http_client;

const TIMEOUT: Duration = Duration::from_secs(10);
const REQUESTS_PER_SECOND: u32 = 5;
/// GeckoTerminal `/onchain/simple/networks/{network}/token_price/{addresses}`
/// accepts at most 100 addresses per request.
const GECKOTERMINAL_TOKEN_PRICE_BATCH_SIZE: usize = 100;

#[derive(Deserialize)]
struct TokenPriceResponse {
    usd: f64,
}

#[derive(Deserialize)]
struct GeckoTerminalTokenPricesResponse {
    data: GeckoTerminalTokenPricesData,
}

#[derive(Deserialize)]
struct GeckoTerminalTokenPricesData {
    attributes: GeckoTerminalTokenPricesAttributes,
}

#[derive(Deserialize, Default)]
struct GeckoTerminalTokenPricesAttributes {
    #[serde(default)]
    market_cap_usd: HashMap<String, Option<String>>,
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

    /// Resolve USD market caps for `addresses` on `network` via the
    /// GeckoTerminal `simple_token_price` endpoint, with FDV fallback when
    /// market cap is unavailable. `network` must be a GeckoTerminal network
    /// id (e.g. `eth`, `base`, `arbitrum`).
    ///
    /// Addresses missing from the response (or returned as `null` market
    /// cap) are simply omitted from the output map.
    pub async fn fetch_market_caps(
        &self,
        network: &str,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let mut out: HashMap<Address, f64> = HashMap::new();
        if addresses.is_empty() {
            return Ok(out);
        }

        let address_strings: Vec<String> = addresses
            .iter()
            .map(|address| address.to_string().to_lowercase())
            .collect();

        for chunk in address_strings.chunks(GECKOTERMINAL_TOKEN_PRICE_BATCH_SIZE) {
            self.rate_limiter.until_ready().await;
            let url = format!(
                "{}/onchain/simple/networks/{}/token_price/{}?include_market_cap=true&mcap_fdv_fallback=true",
                self.base_url,
                network,
                chunk.join(","),
            );
            let response: GeckoTerminalTokenPricesResponse = self
                .client
                .get(url)
                .header("x-cg-pro-api-key", self.api_key.clone())
                .send()
                .await
                .with_context(|| {
                    format!("Could not fetch market caps from GeckoTerminal on network {network}")
                })?
                .json()
                .await
                .with_context(|| {
                    format!(
                        "Could not deserialize GeckoTerminal market cap response on network {network}"
                    )
                })?;

            for (address_str, market_cap) in response.data.attributes.market_cap_usd {
                let Some(market_cap_str) = market_cap else {
                    continue;
                };
                let address: Address = address_str.parse().with_context(|| {
                    format!("Invalid address {address_str} in GeckoTerminal market cap response")
                })?;
                let market_cap: f64 = market_cap_str.parse().with_context(|| {
                    format!(
                        "Invalid market_cap_usd {market_cap_str} for {address_str} in GeckoTerminal response"
                    )
                })?;
                out.insert(address, market_cap);
            }
        }

        Ok(out)
    }
}
