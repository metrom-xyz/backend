use std::{collections::HashMap, num::NonZeroU32, time::Duration};

use alloy::primitives::U256;
use anyhow::Context;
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
    fungible_assets::{FungibleAssetsDataSource, FungibleAssetsPosition},
};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RPS: u32 = 3;

#[derive(Deserialize)]
struct TokenInfoResponse {
    total_supply: SerdeU256,
}

#[derive(Deserialize)]
struct TokenHolderAddress {
    hash: SerdeAddress,
    is_contract: bool,
}

#[derive(Deserialize)]
struct TokenHolder {
    address: TokenHolderAddress,
    value: SerdeU256,
}

#[derive(Deserialize)]
struct TokenHolderNextPageParams {
    value: usize,
    address_hash: SerdeAddress,
    items_count: usize,
}

#[derive(Deserialize)]
struct TokenHoldersResponse {
    items: Vec<TokenHolder>,
    next_page_params: Option<TokenHolderNextPageParams>,
}

pub struct BlockscoutApiClient {
    url: String,
    api_key: Option<String>,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl BlockscoutApiClient {
    pub fn new(
        url: String,
        api_key: Option<String>,
    ) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            url: url.trim_end_matches("/").into(),
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(MAX_RPS).unwrap())),
        })
    }

    fn build_url(&self, endpoint_and_query: String) -> String {
        format!(
            "{}{}{}",
            self.url,
            endpoint_and_query,
            self.api_key
                .as_ref()
                .map(|api_key| format!("&apikey={api_key}"))
                .unwrap_or("".into())
        )
    }
}

#[async_trait::async_trait]
impl DataSource for BlockscoutApiClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        // we assume the Blockscout API to always be ready
        Ok(true)
    }
}

#[async_trait::async_trait]
impl FungibleAssetsDataSource for BlockscoutApiClient {
    async fn fetch_current_positions(
        &self,
        asset: Address,
    ) -> anyhow::Result<HashMap<Address, FungibleAssetsPosition>> {
        let mut next_page_params: Option<TokenHolderNextPageParams> = None;

        let mut positions = HashMap::new();
        loop {
            self.rate_limiter.until_ready().await;
            let response = self
                .client
                .get(self.build_url(format!(
                    "/tokens/{}/holders{}",
                    asset,
                    next_page_params
                        .map(|params| format!(
                            "?value={}&address_hash={}&items_count={}",
                            params.value, params.address_hash.0, params.items_count
                        ))
                        .unwrap_or("".into())
                )))
                .send()
                .await
                .with_context(|| format!("Could not fetch holders for token with address {asset}"))?
                .json::<TokenHoldersResponse>()
                .await
                .with_context(|| {
                    format!("Could not deserialize holders response for token with address {asset}")
                })?;

            for item in response.items {
                positions
                    .entry(item.address.hash.0)
                    .or_insert_with(|| FungibleAssetsPosition {
                        is_contract: item.address.is_contract,
                        balance: U256::ZERO,
                    })
                    .balance += item.value.0;
            }

            if response.next_page_params.is_some() {
                next_page_params = response.next_page_params;
            } else {
                break;
            }
        }

        Ok(positions)
    }

    async fn fetch_total_supply(&self, asset: Address) -> anyhow::Result<U256> {
        self.rate_limiter.until_ready().await;
        Ok(self
            .client
            .get(self.build_url(format!("/tokens/{asset}")))
            .send()
            .await
            .with_context(|| {
                format!("Could not fetch total supply for token with address {asset}")
            })?
            .json::<TokenInfoResponse>()
            .await
            .with_context(|| {
                format!(
                    "Could not deserialize total supply response for token with address {asset}"
                )
            })?
            .total_supply
            .0)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_strip_end_slash_from_url() {
        let expected: String = "http://foo.bar".into();
        assert_eq!(
            BlockscoutApiClient::new("http://foo.bar/".into(), None)
                .unwrap()
                .url,
            expected
        )
    }
}

// TODO: uncomment this when you want to test the data fetching
// #[cfg(test)]
// mod test {
//     use super::*;

//     use alloy::primitives::address;

//     #[tokio::test]
//     async fn test_fetch_positions() {
//         let positions = BlockscoutApiClient::new("https://eth.blockscout.com/api/v2".into(), None)
//             .unwrap()
//             .fetch_current_positions(address!("2c2f0ffbfa1b8b9c85400f1726e1bc0892e63d9f").into())
//             .await
//             .unwrap();
//     }
// }
