use std::collections::HashMap;

use alloy::primitives::{I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    positions::BaseWeightedPosition,
    serde::{SerdeAddress, SerdeU256},
};
use serde::Deserialize;

use crate::{
    blockscout::BlockscoutApiClient,
    traits::{DataSource, fungible_assets::FungibleAssetsDataSource},
};

#[async_trait::async_trait]
impl DataSource for BlockscoutApiClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        // we assume the Blockscout API to always be ready
        Ok(true)
    }
}

#[derive(Deserialize)]
struct TokenInfoResponse {
    total_supply: SerdeU256,
}

#[derive(Deserialize)]
struct TokenHolderAddress {
    hash: SerdeAddress,
    is_contract: bool,
    name: Option<String>,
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

#[async_trait::async_trait]
impl FungibleAssetsDataSource for BlockscoutApiClient {
    async fn fetch_current_positions(
        &self,
        asset: Address,
    ) -> anyhow::Result<Vec<BaseWeightedPosition>> {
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
                // Exclude contracts that are not Gnosis safes, as they are most likely forwarders
                if item.address.is_contract
                    && item
                        .address
                        .name
                        .is_none_or(|name| !name.contains("GnosisSafe"))
                {
                    continue;
                }

                let value_as_delta: I256 = item.value.0.try_into().with_context(|| format!(
                    "Could not convert user {} balance {} to I256 while fetching positions for asset {}",
                    item.address.hash.0, item.value.0, asset
                ))?;

                positions
                    .entry(item.address.hash.0)
                    .or_insert_with(|| {
                        BaseWeightedPosition::new_non_negative(
                            item.address.hash.0.into(),
                            item.address.hash.0,
                            U256::ZERO,
                            None,
                        )
                    })
                    .apply_weight_delta_no_negative_weight(value_as_delta)
                    .with_context(|| format!(
                        "Could not apply balance delta {} for user {} while fetching positions for asset {}",
                        value_as_delta, item.address.hash.0, asset
                    ))?;
            }

            if response.next_page_params.is_some() {
                next_page_params = response.next_page_params;
            } else {
                break;
            }
        }

        Ok(positions.into_values().collect())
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
