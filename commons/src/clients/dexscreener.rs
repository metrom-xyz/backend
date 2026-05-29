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

const TIMEOUT: Duration = Duration::from_secs(20);
const REQUESTS_PER_SECOND: u32 = 1;

#[derive(Deserialize)]
struct PairsResponse {
    #[serde(default)]
    pairs: Vec<PairData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairData {
    pair_address: String,
    dex_id: String,
    base_token: PairTokenData,
    quote_token: PairTokenData,
    price_usd: Option<String>,
    liquidity: Option<PairLiquidityData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairTokenData {
    address: String,
    symbol: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairLiquidityData {
    usd: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct DexScreenerPool {
    pub address: Address,
    pub dex_id: String,
    pub base_token_symbol: Option<String>,
    pub quote_token_symbol: Option<String>,
    pub reserve_in_usd: Option<f64>,
}

pub struct DexScreenerClient {
    base_url: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl DexScreenerClient {
    pub fn new() -> anyhow::Result<Self> {
        Self::new_with_base_url("https://api.dexscreener.com".into())
    }

    pub fn new_with_base_url(base_url: String) -> anyhow::Result<Self> {
        Ok(Self {
            base_url,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(REQUESTS_PER_SECOND).unwrap(),
            )),
        })
    }

    async fn fetch_pairs(&self, url: String) -> anyhow::Result<Vec<PairData>> {
        self.rate_limiter.until_ready().await;
        let raw = self
            .client
            .get(&url)
            .send()
            .await
            .with_context(|| format!("Could not GET DexScreener endpoint {url}"))?;
        let status = raw.status();
        let body = raw
            .text()
            .await
            .with_context(|| format!("Could not read DexScreener response body for {url}"))?;
        let response: PairsResponse = serde_json::from_str(&body).with_context(|| {
            format!(
                "Could not deserialize DexScreener response (status {status}, url {url}): body = {}",
                crate::clients::truncate_for_log(&body, 2048)
            )
        })?;
        Ok(response.pairs)
    }

    pub async fn fetch_token_prices(
        &self,
        chain: &str,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let queried: HashSet<Address> = addresses;
        let csv = queried
            .iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
            .join(",");

        let url = format!("{}/tokens/v1/{}/{}", self.base_url, chain, csv);
        let pairs = self.fetch_pairs(url).await?;

        let mut best: HashMap<Address, (f64, f64)> = HashMap::new();
        for pair in pairs {
            let Some(price_str) = pair.price_usd else {
                continue;
            };
            let Ok(price) = price_str.parse::<f64>() else {
                continue;
            };
            let liquidity = pair.liquidity.and_then(|l| l.usd).unwrap_or(0.0);
            for token in [&pair.base_token, &pair.quote_token] {
                let Ok(address) = token.address.parse::<Address>() else {
                    continue;
                };
                if !queried.contains(&address) {
                    continue;
                }
                let entry = best.entry(address).or_insert((0.0, f64::NEG_INFINITY));
                if liquidity > entry.1 {
                    *entry = (price, liquidity);
                }
            }
        }

        Ok(best
            .into_iter()
            .map(|(addr, (price, _))| (addr, price))
            .collect())
    }

    pub async fn fetch_pools(
        &self,
        chain: &str,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, DexScreenerPool>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let csv = addresses
            .into_iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
            .join(",");

        let url = format!("{}/latest/dex/pairs/{}/{}", self.base_url, chain, csv);
        let pairs = self.fetch_pairs(url).await?;

        let mut out = HashMap::with_capacity(pairs.len());
        for pair in pairs {
            let Ok(address) = pair.pair_address.parse::<Address>() else {
                continue;
            };
            let reserve_in_usd = pair.liquidity.and_then(|l| l.usd);
            out.insert(
                address,
                DexScreenerPool {
                    address,
                    dex_id: pair.dex_id,
                    base_token_symbol: pair.base_token.symbol,
                    quote_token_symbol: pair.quote_token.symbol,
                    reserve_in_usd,
                },
            );
        }

        Ok(out)
    }
}
