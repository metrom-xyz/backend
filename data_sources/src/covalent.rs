use std::{collections::HashMap, num::NonZeroU32, time::Duration};

use alloy::primitives::{B256, U256};
use anyhow::{Context, anyhow};
use chrono::NaiveDateTime;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::{
        address::Address,
        serde::{SerdeAddress, SerdeU256},
    },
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

#[derive(Deserialize)]
struct CovalentHolderItem {
    address: SerdeAddress,
    balance: SerdeU256,
}

#[derive(Deserialize)]
struct CovalentPagination {
    has_more: bool,
}

#[derive(Deserialize)]
struct CovalentDataEnvelope<T> {
    items: Vec<T>,
    pagination: Option<CovalentPagination>,
}

#[derive(Deserialize)]
struct CovalentResponse<T> {
    data: Option<CovalentDataEnvelope<T>>,
    error: bool,
    error_message: Option<String>,
}

pub struct CovalentApiClient {
    chain_id: i32,
    url: String,
    api_key: String,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl CovalentApiClient {
    pub fn new(
        chain_id: i32,
        url: String,
        api_key: String,
    ) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            chain_id,
            url: url.trim_end_matches('/').into(),
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(MAX_RPS).unwrap())),
        })
    }

    fn token_holders_url(&self, asset: Address, _block_number: i64, page_number: u32) -> String {
        format!(
            "{}/v1/{}/tokens/{}/token_holders_v2/?page-size=1000&page-number={}",
            self.url, self.chain_id, asset, page_number,
        )
    }

    fn support_probe_url(&self, asset: Address) -> String {
        format!(
            "{}/v1/{}/tokens/{}/token_holders_v2/?page-number=0",
            self.url, self.chain_id, asset,
        )
    }

    async fn fetch_holders_page(
        &self,
        asset: Address,
        block_number: i64,
        page_number: u32,
    ) -> anyhow::Result<CovalentDataEnvelope<CovalentHolderItem>> {
        self.rate_limiter.until_ready().await;

        let response: CovalentResponse<CovalentHolderItem> = self
            .client
            .get(self.token_holders_url(asset, block_number, page_number))
            .bearer_auth(&self.api_key)
            .send()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch holders page {page_number} for token {asset} at block {block_number}"
                )
            })?
            .json()
            .await
            .with_context(|| {
                format!("Could not deserialize holders page {page_number} for token {asset}")
            })?;

        if response.error {
            return Err(anyhow!(
                "Covalent error fetching holders for {asset} at block {block_number}: {}",
                response.error_message.unwrap_or_default()
            ));
        }

        response.data.ok_or_else(|| {
            anyhow!(
                "Covalent returned no data for holders of token {asset} at block {block_number}"
            )
        })
    }
}

#[async_trait::async_trait]
impl DataSource for CovalentApiClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        // Covalent indexes very close to chain tip; treat as always ready.
        // Block-availability surfaces as a 4xx on the actual fetch.
        Ok(true)
    }
}

#[async_trait::async_trait]
impl FungibleAssetsDataSource for CovalentApiClient {
    async fn fetch_positions(
        &self,
        asset: Address,
        block_number: i64,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let mut positions: HashMap<Address, U256> = HashMap::new();
        let mut page_number: u32 = 0;

        loop {
            let envelope = self
                .fetch_holders_page(asset, block_number, page_number)
                .await?;

            for item in envelope.items {
                let address = item.address.0;
                if DEFAULT_BLACKLISTED_ADDRESSES.contains(&address) {
                    continue;
                }
                positions
                    .entry(address)
                    .and_modify(|b| *b += item.balance.0)
                    .or_insert(item.balance.0);
            }

            match envelope.pagination {
                Some(p) if p.has_more => page_number += 1,
                _ => break,
            }
        }

        Ok(positions)
    }

    async fn is_asset_supported(&self, asset: Address) -> anyhow::Result<bool> {
        self.rate_limiter.until_ready().await;

        let response: CovalentResponse<CovalentHolderItem> = self
            .client
            .get(self.support_probe_url(asset))
            .bearer_auth(&self.api_key)
            .send()
            .await
            .with_context(|| format!("Could not probe Covalent support for token {asset}"))?
            .json()
            .await
            .with_context(|| {
                format!("Could not deserialize Covalent support probe response for token {asset}")
            })?;

        if response.error {
            return Ok(false);
        }

        let envelope = match response.data {
            Some(envelope) => envelope,
            None => return Ok(false),
        };

        Ok(!envelope.items.is_empty())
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
        matchers::{method, path_regex},
    };

    use super::*;

    fn client(server: &MockServer) -> CovalentApiClient {
        CovalentApiClient::new(1, server.uri(), "key".into()).unwrap()
    }

    #[test]
    fn test_strip_end_slash_from_url() {
        let c =
            CovalentApiClient::new(1, "https://api.covalenthq.com/".into(), "key".into()).unwrap();
        assert_eq!(c.url, "https://api.covalenthq.com");
    }

    #[tokio::test]
    async fn test_is_asset_supported_true() {
        let server = MockServer::start().await;
        let asset = Address::random();

        Mock::given(method("GET"))
            .and(path_regex(r"^/v1/1/tokens/.+/token_holders_v2/$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": {
                    "items": [{
                        "address": asset.to_string(),
                        "balance": "100"
                    }],
                    "pagination": null
                },
                "error": false,
                "error_message": null
            })))
            .mount(&server)
            .await;

        let c = client(&server);
        assert!(c.is_asset_supported(asset).await.unwrap());
    }

    #[tokio::test]
    async fn test_is_asset_supported_false_on_error() {
        let server = MockServer::start().await;
        let asset = Address::random();

        Mock::given(method("GET"))
            .and(path_regex(r"^/v1/1/tokens/.+/token_holders_v2/$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": null,
                "error": true,
                "error_message": "Token not found"
            })))
            .mount(&server)
            .await;

        let c = client(&server);
        assert!(!c.is_asset_supported(asset).await.unwrap());
    }

    #[tokio::test]
    async fn test_is_asset_supported_false_on_empty_items() {
        let server = MockServer::start().await;
        let asset = Address::random();

        Mock::given(method("GET"))
            .and(path_regex(r"^/v1/1/tokens/.+/token_holders_v2/$"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "data": { "items": [], "pagination": null },
                "error": false,
                "error_message": null
            })))
            .mount(&server)
            .await;

        let c = client(&server);
        assert!(!c.is_asset_supported(asset).await.unwrap());
    }
}
