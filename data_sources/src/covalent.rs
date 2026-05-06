use std::{collections::HashMap, num::NonZeroU32, time::Duration};

use alloy::primitives::U256;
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
    DataSource,
    fungible_assets::{DEFAULT_BLACKLISTED_ADDRESSES, FungibleAssetsDataSource},
};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RPS: u32 = 5;
const PAGE_SIZE: u32 = 1000;

#[derive(Deserialize)]
struct CovalentHolderItem {
    address: SerdeAddress,
    balance: SerdeU256,
    total_supply: Option<SerdeU256>,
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

    fn token_holders_url(
        &self,
        asset: Address,
        block_number: i64,
        page_number: u32,
        page_size: u32,
    ) -> String {
        format!(
            "{}/v1/{}/tokens/{}/token_holders_v2/?block-height={}&page-size={}&page-number={}",
            self.url, self.chain_id, asset, block_number, page_size, page_number,
        )
    }

    async fn fetch_holders_page(
        &self,
        asset: Address,
        block_number: i64,
        page_number: u32,
        page_size: u32,
    ) -> anyhow::Result<CovalentDataEnvelope<CovalentHolderItem>> {
        self.rate_limiter.until_ready().await;

        let response: CovalentResponse<CovalentHolderItem> = self
            .client
            .get(self.token_holders_url(asset, block_number, page_number, page_size))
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
            anyhow!("Covalent returned no data for holders of token {asset} at block {block_number}")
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
                .fetch_holders_page(asset, block_number, page_number, PAGE_SIZE)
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

    async fn fetch_total_supply(
        &self,
        asset: Address,
        block_number: i64,
    ) -> anyhow::Result<U256> {
        let envelope = self.fetch_holders_page(asset, block_number, 0, 1).await?;
        let item = envelope.items.into_iter().next().ok_or_else(|| {
            anyhow!("No holders returned for token {asset} at block {block_number}")
        })?;
        item.total_supply.map(|s| s.0).ok_or_else(|| {
            anyhow!("No total_supply field in Covalent response for token {asset}")
        })
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_strip_end_slash_from_url() {
        let client =
            CovalentApiClient::new(1, "https://api.covalenthq.com/".into(), "key".into()).unwrap();
        assert_eq!(client.url, "https://api.covalenthq.com");
    }
}
