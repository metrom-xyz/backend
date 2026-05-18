use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    time::Duration,
};

use anyhow::{Context, anyhow};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use serde::Deserialize;

use crate::{
    clients::RetryableReqwestClient,
    types::{address::Address, serde::SerdeAddress},
};

use super::get_retryable_http_client;

const TIMEOUT: Duration = Duration::from_secs(10);
const REQUESTS_PER_SECOND: u32 = 5;

#[derive(Deserialize)]
struct CovalentPricingResponse {
    data: Option<Vec<CovalentHistoricalPriceItem>>,
    error: bool,
    error_message: Option<String>,
}

#[derive(Deserialize)]
struct CovalentHistoricalPriceItem {
    contract_address: SerdeAddress,
    items: Vec<CovalentHistoricalPricePoint>,
}

#[derive(Deserialize)]
struct CovalentHistoricalPricePoint {
    price: Option<f64>,
}

pub struct CovalentPricesClient {
    base_url: String,
    api_key: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl CovalentPricesClient {
    pub fn new(api_key: String) -> anyhow::Result<Self> {
        Self::new_with_base_url("https://api.covalenthq.com".into(), api_key)
    }

    pub fn new_with_base_url(base_url: String, api_key: String) -> anyhow::Result<Self> {
        Ok(Self {
            base_url: base_url.trim_end_matches('/').into(),
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(REQUESTS_PER_SECOND).unwrap(),
            )),
        })
    }

    pub async fn fetch_prices(
        &self,
        chain_slug: &str,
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
            "{}/v1/pricing/historical_by_addresses_v2/{}/USD/{}/",
            self.base_url, chain_slug, csv,
        );

        let raw = self
            .client
            .get(&url)
            .bearer_auth(&self.api_key)
            .send()
            .await
            .with_context(|| format!("Could not GET Covalent pricing endpoint {url}"))?;
        let status = raw.status();
        let body = raw
            .text()
            .await
            .with_context(|| format!("Could not read Covalent pricing response body for {url}"))?;
        let response: CovalentPricingResponse = serde_json::from_str(&body).with_context(|| {
            format!(
                "Could not deserialize Covalent pricing response (status {status}, url {url}): body = {}",
                crate::clients::truncate_for_log(&body, 2048)
            )
        })?;

        if response.error {
            return Err(anyhow!(
                "Covalent error fetching prices: {}",
                response.error_message.unwrap_or_default()
            ));
        }

        let items = match response.data {
            Some(items) => items,
            None => return Ok(HashMap::new()),
        };

        let mut out = HashMap::with_capacity(items.len());
        for entry in items {
            let Some(point) = entry.items.into_iter().next() else {
                continue;
            };
            let Some(price) = point.price else {
                continue;
            };
            out.insert(entry.contract_address.0, price);
        }

        Ok(out)
    }
}

#[cfg(test)]
mod test {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path_regex},
    };

    use super::*;

    #[tokio::test]
    async fn test_fetch_prices_skips_null_prices() {
        let server = MockServer::start().await;
        let priced = Address::random();
        let null_priced = Address::random();

        Mock::given(method("GET"))
            .and(path_regex(
                r"^/v1/pricing/historical_by_addresses_v2/test-chain/USD/.+/$",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    {
                        "contract_address": priced.to_string(),
                        "items": [{ "price": 1.5 }]
                    },
                    {
                        "contract_address": null_priced.to_string(),
                        "items": [{ "price": null }]
                    }
                ],
                "error": false,
                "error_message": null
            })))
            .mount(&server)
            .await;

        let client = CovalentPricesClient::new_with_base_url(server.uri(), "k".into()).unwrap();
        let mut input = HashSet::new();
        input.insert(priced);
        input.insert(null_priced);

        let prices = client.fetch_prices("test-chain", input).await.unwrap();
        assert_eq!(prices.get(&priced).copied(), Some(1.5));
        assert!(!prices.contains_key(&null_priced));
    }

    #[tokio::test]
    async fn test_fetch_prices_empty_input_no_call() {
        let server = MockServer::start().await;
        let client = CovalentPricesClient::new_with_base_url(server.uri(), "k".into()).unwrap();
        let prices = client
            .fetch_prices("test-chain", HashSet::new())
            .await
            .unwrap();
        assert!(prices.is_empty());
    }

    #[tokio::test]
    async fn test_fetch_prices_propagates_error_response() {
        let server = MockServer::start().await;
        let asset = Address::random();

        Mock::given(method("GET"))
            .and(path_regex(
                r"^/v1/pricing/historical_by_addresses_v2/test-chain/USD/.+/$",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": null,
                "error": true,
                "error_message": "boom"
            })))
            .mount(&server)
            .await;

        let client = CovalentPricesClient::new_with_base_url(server.uri(), "k".into()).unwrap();
        let mut input = HashSet::new();
        input.insert(asset);

        let err = client.fetch_prices("test-chain", input).await.unwrap_err();
        assert!(err.to_string().contains("boom"));
    }

    // Live opt-in test against real Covalent API.
    // Run with: COVALENT_API_KEY=<key> cargo test -p metrom-commons --lib clients::covalent::test::live_ -- --ignored --nocapture
    // Skipped on CI by default to avoid burning Covalent quota.
    #[tokio::test]
    #[ignore]
    async fn live_fetch_token_price_on_base_and_megaeth() {
        let api_key = match std::env::var("COVALENT_API_KEY") {
            Ok(key) => key,
            Err(_) => {
                println!("COVALENT_API_KEY not set; skipping live test");
                return;
            }
        };

        let client = CovalentPricesClient::new(api_key).unwrap();
        let asset: Address = "0xc338D75F175EA57777Ddc3b933bBFa0C1344ad24"
            .parse()
            .unwrap();

        let mut input = HashSet::new();
        input.insert(asset);

        for slug in &["base-mainnet", "megaeth-mainnet"] {
            match client.fetch_prices(slug, input.clone()).await {
                Ok(prices) => println!("{slug}: {prices:?}"),
                Err(err) => {
                    println!("{slug}: ERROR");
                    for (i, cause) in err.chain().enumerate() {
                        println!("  [{i}] {cause}");
                    }
                    panic!("{slug} fetch_prices failed");
                }
            }
        }
    }
}
