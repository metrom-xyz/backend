use std::{collections::HashMap, num::NonZeroU32, str::FromStr, time::Duration};

use alloy::{
    hex::ToHexExt,
    primitives::{B256, U256},
};
use anyhow::{Context, anyhow};
use chrono::NaiveDateTime;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::{address::Address, serde::SerdeAddress},
};
use serde::Deserialize;

use crate::traits::{
    DataSource, Update,
    fungible_assets::{
        DEFAULT_BLACKLISTED_ADDRESSES, FungibleAssetUpdateEvent, FungibleAssetsDataSource,
    },
};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RPS: u32 = 5;
const PAGE_SIZE: u32 = 100;

#[derive(Deserialize)]
struct TheGraphHolderItem {
    address: SerdeAddress,
    amount: String,
}

#[derive(Deserialize)]
struct TheGraphHoldersResponse {
    data: Option<Vec<TheGraphHolderItem>>,
}

#[derive(Deserialize)]
struct TheGraphTokenMetadataResponse {
    /// Non-empty when the contract is indexed; empty array (with status 200)
    /// for unindexed contracts including the zero address.
    data: Option<Vec<serde::de::IgnoredAny>>,
}

pub struct TheGraphTokenApiClient {
    url: String,
    api_key: String,
    network: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl TheGraphTokenApiClient {
    pub fn new(
        url: String,
        api_key: String,
        network: String,
    ) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            url: url.trim_end_matches('/').into(),
            api_key,
            network,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(MAX_RPS).unwrap())),
        })
    }

    fn holders_url(&self, asset: Address, page: u32) -> String {
        // The Token API rejects EIP-55 checksummed (mixed-case) contract
        // addresses, so we force lowercase via `encode_hex_with_prefix`
        // rather than Address's Display.
        format!(
            "{}/v1/evm/holders?network={}&contract={}&limit={}&page={}",
            self.url,
            self.network,
            asset.encode_hex_with_prefix(),
            PAGE_SIZE,
            page,
        )
    }

    fn token_metadata_url(&self, asset: Address) -> String {
        format!(
            "{}/v1/evm/tokens?network={}&contract={}",
            self.url,
            self.network,
            asset.encode_hex_with_prefix(),
        )
    }

    async fn fetch_holders_page(
        &self,
        asset: Address,
        page: u32,
    ) -> anyhow::Result<Vec<TheGraphHolderItem>> {
        self.rate_limiter.until_ready().await;

        let response: TheGraphHoldersResponse = self
            .client
            .get(self.holders_url(asset, page))
            .bearer_auth(&self.api_key)
            .send()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch holders page {page} for token {asset} on network {}",
                    self.network
                )
            })?
            .json()
            .await
            .with_context(|| {
                format!("Could not deserialize holders page {page} for token {asset}")
            })?;

        Ok(response.data.unwrap_or_default())
    }
}

#[async_trait::async_trait]
impl DataSource for TheGraphTokenApiClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        // The Graph Token API is current-state only. Treat as always ready;
        // upstream callers must accept that `fetch_positions` returns the
        // latest snapshot regardless of the requested block number.
        Ok(true)
    }
}

#[async_trait::async_trait]
impl FungibleAssetsDataSource for TheGraphTokenApiClient {
    async fn fetch_positions(
        &self,
        asset: Address,
        _block_number: i64,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let mut positions: HashMap<Address, U256> = HashMap::new();
        let mut page: u32 = 1;

        loop {
            let items = self.fetch_holders_page(asset, page).await?;
            let received = items.len();

            for item in items {
                let address = item.address.0;
                if DEFAULT_BLACKLISTED_ADDRESSES.contains(&address) {
                    continue;
                }
                let balance = U256::from_str(&item.amount).map_err(|err| {
                    anyhow!(
                        "Could not parse balance {} for holder {} of token {}: {err}",
                        item.amount,
                        address,
                        asset
                    )
                })?;
                positions
                    .entry(address)
                    .and_modify(|b| *b += balance)
                    .or_insert(balance);
            }

            if received < PAGE_SIZE as usize {
                break;
            }
            page += 1;
        }

        Ok(positions)
    }

    async fn is_asset_supported(&self, asset: Address) -> anyhow::Result<bool> {
        self.rate_limiter.until_ready().await;

        let response = self
            .client
            .get(self.token_metadata_url(asset))
            .bearer_auth(&self.api_key)
            .send()
            .await
            .with_context(|| format!("Could not probe Token API support for token {asset}"))?;

        if !response.status().is_success() {
            return Ok(false);
        }

        let body: TheGraphTokenMetadataResponse = response.json().await.with_context(|| {
            format!("Could not deserialize Token API metadata response for token {asset}")
        })?;

        Ok(body.data.is_some_and(|items| !items.is_empty()))
    }

    fn supports_fungible_asset_updates(&self) -> bool {
        false
    }

    async fn fetch_transfers(
        &self,
        _asset: Address,
        _from_block: i64,
        _to_block: i64,
    ) -> anyhow::Result<Vec<Update<FungibleAssetUpdateEvent>>> {
        anyhow::bail!("This data source does not support fungible asset updates")
    }

    fn supports_jit_indexing(&self) -> bool {
        false
    }

    async fn register_jit_indexing_task(
        &self,
        _asset: Address,
        _campaign_id: B256,
        _from_time: NaiveDateTime,
        _to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        anyhow::bail!("This data source does not support JIT indexing")
    }
}

#[cfg(test)]
mod test {
    use serde_json::json;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path, query_param},
    };

    use super::*;

    fn client(server: &MockServer) -> TheGraphTokenApiClient {
        TheGraphTokenApiClient::new(server.uri(), "key".into(), "arbitrum-one".into()).unwrap()
    }

    #[test]
    fn test_strip_trailing_slash_from_url() {
        let c = TheGraphTokenApiClient::new(
            "https://api.pinax.network/".into(),
            "key".into(),
            "arbitrum-one".into(),
        )
        .unwrap();
        assert_eq!(c.url, "https://api.pinax.network");
    }

    #[tokio::test]
    async fn test_fetch_positions_single_page() {
        let server = MockServer::start().await;
        let asset: Address = "0xfc8b4e2f2773BEDcD14bE22951144a5C7f863Fad"
            .parse()
            .unwrap();
        let holder_a: Address = "0x1111111111111111111111111111111111111111"
            .parse()
            .unwrap();
        let holder_b: Address = "0x2222222222222222222222222222222222222222"
            .parse()
            .unwrap();

        Mock::given(method("GET"))
            .and(path("/v1/evm/holders"))
            .and(query_param("network", "arbitrum-one"))
            .and(query_param("contract", &asset.encode_hex_with_prefix()))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    { "address": holder_a.to_string(), "amount": "1000000000000000000" },
                    { "address": holder_b.to_string(), "amount": "500000000000000000" }
                ]
            })))
            .mount(&server)
            .await;

        let positions = client(&server).fetch_positions(asset, 0).await.unwrap();
        assert_eq!(positions.len(), 2);
        assert_eq!(
            positions.get(&holder_a).unwrap(),
            &U256::from(1_000_000_000_000_000_000u128)
        );
        assert_eq!(
            positions.get(&holder_b).unwrap(),
            &U256::from(500_000_000_000_000_000u128)
        );
    }

    #[tokio::test]
    async fn test_fetch_positions_paginates() {
        let server = MockServer::start().await;
        let asset: Address = "0xfc8b4e2f2773BEDcD14bE22951144a5C7f863Fad"
            .parse()
            .unwrap();

        // Page 1 is full (PAGE_SIZE items) -> client must request page 2.
        let mut page_one = Vec::with_capacity(PAGE_SIZE as usize);
        for i in 0..PAGE_SIZE {
            let addr = format!("0x{:040x}", i + 1);
            page_one.push(json!({ "address": addr, "amount": "1" }));
        }

        Mock::given(method("GET"))
            .and(path("/v1/evm/holders"))
            .and(query_param("page", "1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": page_one })))
            .mount(&server)
            .await;

        let page_two_holder = "0xdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef";
        Mock::given(method("GET"))
            .and(path("/v1/evm/holders"))
            .and(query_param("page", "2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{ "address": page_two_holder, "amount": "42" }]
            })))
            .mount(&server)
            .await;

        let positions = client(&server).fetch_positions(asset, 0).await.unwrap();
        assert_eq!(positions.len(), PAGE_SIZE as usize + 1);
        assert_eq!(
            positions
                .get(&page_two_holder.parse::<Address>().unwrap())
                .unwrap(),
            &U256::from(42u64)
        );
    }

    #[tokio::test]
    async fn test_fetch_positions_strips_blacklisted_addresses() {
        let server = MockServer::start().await;
        let asset: Address = "0xfc8b4e2f2773BEDcD14bE22951144a5C7f863Fad"
            .parse()
            .unwrap();

        Mock::given(method("GET"))
            .and(path("/v1/evm/holders"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [
                    { "address": "0x0000000000000000000000000000000000000000", "amount": "10" },
                    { "address": "0x000000000000000000000000000000000000dead", "amount": "20" },
                    { "address": "0x1111111111111111111111111111111111111111", "amount": "30" }
                ]
            })))
            .mount(&server)
            .await;

        let positions = client(&server).fetch_positions(asset, 0).await.unwrap();
        assert_eq!(positions.len(), 1);
        assert!(
            positions.contains_key(
                &"0x1111111111111111111111111111111111111111"
                    .parse::<Address>()
                    .unwrap()
            )
        );
    }

    #[tokio::test]
    async fn test_is_asset_supported_true_with_metadata() {
        let server = MockServer::start().await;
        let asset: Address = "0xfc8b4e2f2773BEDcD14bE22951144a5C7f863Fad"
            .parse()
            .unwrap();

        Mock::given(method("GET"))
            .and(path("/v1/evm/tokens"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": [{
                    "symbol": "USDC",
                    "name": "USD Coin",
                    "decimals": 6
                }]
            })))
            .mount(&server)
            .await;

        assert!(client(&server).is_asset_supported(asset).await.unwrap());
    }

    #[tokio::test]
    async fn test_is_asset_supported_false_on_404() {
        let server = MockServer::start().await;
        let asset: Address = "0xfc8b4e2f2773BEDcD14bE22951144a5C7f863Fad"
            .parse()
            .unwrap();

        Mock::given(method("GET"))
            .and(path("/v1/evm/tokens"))
            .respond_with(ResponseTemplate::new(404))
            .mount(&server)
            .await;

        assert!(!client(&server).is_asset_supported(asset).await.unwrap());
    }

    #[tokio::test]
    async fn test_is_asset_supported_false_on_empty_data() {
        let server = MockServer::start().await;
        let asset: Address = "0xfc8b4e2f2773BEDcD14bE22951144a5C7f863Fad"
            .parse()
            .unwrap();

        Mock::given(method("GET"))
            .and(path("/v1/evm/tokens"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "data": [] })))
            .mount(&server)
            .await;

        assert!(!client(&server).is_asset_supported(asset).await.unwrap());
    }

    /// Live integration test against the real Token API. Disabled by default;
    /// run with `cargo test -p metrom-data-sources -- --ignored \
    /// the_graph_token_api::test::test_live_fetch_positions_arbitrum`.
    /// Requires `THEGRAPH_TOKEN_API_KEY` env var.
    #[tokio::test]
    #[ignore = "hits the real Token API, requires THEGRAPH_TOKEN_API_KEY env var"]
    async fn test_live_fetch_positions_arbitrum() {
        let api_key = std::env::var("THEGRAPH_TOKEN_API_KEY")
            .expect("THEGRAPH_TOKEN_API_KEY env var required");
        let client = TheGraphTokenApiClient::new(
            "https://api.pinax.network".into(),
            api_key.clone(),
            "arbitrum-one".into(),
        )
        .unwrap();
        let asset: Address = "0xfc8b4e2f2773BEDcD14bE22951144a5C7f863Fad"
            .parse()
            .unwrap();

        // Dump the raw API responses BEFORE asserting anything so we can see
        // exactly what came back when assertions later fail. Run with
        // `-- --nocapture` to view this output.
        let metadata_url = client.token_metadata_url(asset);
        let holders_url = client.holders_url(asset, 1);
        println!("metadata URL: {metadata_url}");
        println!("holders  URL: {holders_url}");

        let raw = reqwest_middleware::reqwest::Client::new()
            .get(&metadata_url)
            .bearer_auth(&api_key)
            .send()
            .await
            .unwrap();
        println!("metadata status: {}", raw.status());
        println!("metadata body  : {}", raw.text().await.unwrap());

        let raw = reqwest_middleware::reqwest::Client::new()
            .get(&holders_url)
            .bearer_auth(&api_key)
            .send()
            .await
            .unwrap();
        println!("holders status: {}", raw.status());
        println!("holders body  : {}", raw.text().await.unwrap());

        assert!(client.is_asset_supported(asset).await.unwrap());
        let positions = client.fetch_positions(asset, 0).await.unwrap();
        println!("{positions:?}");
    }
}
