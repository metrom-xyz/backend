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

#[derive(Deserialize)]
struct TokenPrice {
    price: f64,
}

#[derive(Deserialize)]
struct TokenPricesResponse {
    coins: HashMap<String, TokenPrice>,
}

pub struct DefiLlamaClient {
    base_url: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl DefiLlamaClient {
    pub fn new() -> anyhow::Result<Self> {
        Self::new_with_base_url("https://coins.llama.fi".into())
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

    async fn fetch_prices_inner(
        &self,
        url: String,
    ) -> anyhow::Result<HashMap<String, HashMap<Address, f64>>> {
        self.rate_limiter.until_ready().await;
        let response = self
            .client
            .get(url)
            .send()
            .await
            .context("Could not get token prices from DefiLlama")?
            .json::<TokenPricesResponse>()
            .await
            .context("Could not deserialize DefiLlama's response")?;

        let mut out: HashMap<String, HashMap<Address, f64>> = HashMap::new();
        for (chain_and_address, wrapped_price) in response.coins {
            let mut split = chain_and_address.split(":");
            let chain: String = split
                .next()
                .with_context(|| {
                    format!("Could not extract chain from string {chain_and_address}")
                })?
                .into();
            let address: String = split
                .next()
                .with_context(|| {
                    format!("Could not extract token address from string {chain_and_address}")
                })?
                .into();
            let address: Address = address
                .parse()
                .with_context(|| format!("Could not parse address {address}"))?;
            out.entry(chain)
                .or_default()
                .insert(address, wrapped_price.price);
        }

        Ok(out)
    }

    pub async fn fetch_prices(
        &self,
        chains_and_addresses: HashMap<String, HashSet<Address>>,
    ) -> anyhow::Result<HashMap<String, HashMap<Address, f64>>> {
        let mut params: Vec<String> = vec![];
        for (chain, addresses) in chains_and_addresses {
            for address in addresses {
                params.push(format!("{}:{}", chain.clone(), address));
            }
        }

        self.fetch_prices_inner(format!(
            "{}/prices/current/{}?searchWidth=4h",
            self.base_url,
            params.join(",")
        ))
        .await
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[tokio::test]
    async fn test_hardcoded_tokens() {
        let mut params: HashMap<String, HashSet<Address>> = HashMap::new();
        params.entry("ethereum".into()).or_default().insert(
            "0xd25f2cc6819fbd34641712122397efbaf9b6a6e2"
                .parse()
                .unwrap(),
        );
        params
            .entry("aptos".into())
            .or_default()
            .insert("0xa".parse().unwrap());

        let mut prices = DefiLlamaClient::new()
            .unwrap()
            .fetch_prices(params)
            .await
            .unwrap();

        assert!(
            prices
                .remove("ethereum")
                .unwrap()
                .remove(
                    &"0xd25f2cc6819fbd34641712122397efbaf9b6a6e2"
                        .parse()
                        .unwrap()
                )
                .is_some()
        );
        assert!(
            prices
                .remove("aptos")
                .unwrap()
                .remove(&"0xa".parse().unwrap())
                .is_some()
        );
    }
}
