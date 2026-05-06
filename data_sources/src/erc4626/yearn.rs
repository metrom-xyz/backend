use std::{sync::Arc, time::Duration};

use alloy::primitives::U256;
use anyhow::{Context, anyhow};
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::address::Address,
};
use serde::Deserialize;

use crate::traits::{
    DataSource,
    erc4626_vault::{Erc4626VaultDataSource, VaultMetadata, VaultSummary},
    fungible_assets::FungibleAssetsDataSource,
};

const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Deserialize, Debug)]
struct YearnUnderlying {
    address: Address,
    #[serde(default)]
    decimals: Option<u8>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct YearnTvl {
    #[serde(default)]
    total_assets: Option<f64>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct YearnVault {
    address: Address,
    name: String,
    symbol: String,
    token: YearnUnderlying,
    #[serde(default)]
    decimals: Option<u8>,
    #[serde(default)]
    total_assets: Option<String>,
    #[serde(default)]
    total_supply: Option<String>,
    #[serde(default)]
    price_per_share: Option<String>,
    #[serde(default)]
    tvl: Option<YearnTvl>,
}

pub struct YearnApiClient {
    chain_id: i32,
    base_url: String,
    client: RetryableReqwestClient,
    fungible_assets: Arc<dyn FungibleAssetsDataSource>,
}

impl YearnApiClient {
    pub fn new(
        chain_id: i32,
        base_url: String,
        fungible_assets: Arc<dyn FungibleAssetsDataSource>,
    ) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            chain_id,
            base_url: base_url.trim_end_matches('/').into(),
            client: get_retryable_http_client(TIMEOUT)?,
            fungible_assets,
        })
    }

    async fn fetch_raw_vault(&self, vault: Address) -> anyhow::Result<YearnVault> {
        let url = format!(
            "{}/v1/chains/{}/vaults/{}",
            self.base_url, self.chain_id, vault
        );
        self.client
            .get(&url)
            .send()
            .await
            .with_context(|| format!("Could not fetch Yearn vault {vault} on chain {}", self.chain_id))?
            .error_for_status()
            .with_context(|| format!("Yearn vault {vault} responded with non-success status"))?
            .json::<YearnVault>()
            .await
            .with_context(|| format!("Could not deserialize Yearn vault {vault} response"))
    }
}

#[async_trait::async_trait]
impl DataSource for YearnApiClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        Ok(true)
    }
}

#[async_trait::async_trait]
impl Erc4626VaultDataSource for YearnApiClient {
    async fn list_vaults(&self) -> anyhow::Result<Vec<VaultSummary>> {
        let url = format!("{}/v1/chains/{}/vaults/all", self.base_url, self.chain_id);
        let raw_vaults: Vec<YearnVault> = self
            .client
            .get(&url)
            .send()
            .await
            .with_context(|| {
                format!("Could not list Yearn vaults on chain {}", self.chain_id)
            })?
            .error_for_status()
            .with_context(|| {
                format!(
                    "Yearn vault listing on chain {} responded with non-success status",
                    self.chain_id
                )
            })?
            .json::<Vec<YearnVault>>()
            .await
            .with_context(|| {
                format!(
                    "Could not deserialize Yearn vault listing on chain {}",
                    self.chain_id
                )
            })?;

        Ok(raw_vaults
            .into_iter()
            .map(|vault| VaultSummary {
                address: vault.address,
                name: vault.name,
                symbol: vault.symbol,
                underlying: vault.token.address,
            })
            .collect())
    }

    /// Yearn's API only exposes current state. When `at_block` is set we
    /// override `total_supply` via the fungible-assets data source (vault
    /// shares are ERC-20s); the remaining fields stay current. This is
    /// acceptable for share-weighted reward distribution where supply at the
    /// tick boundary is the load-bearing input. Callers that need
    /// block-pinned `total_assets` / `price_per_share` must derive them
    /// separately (see step 12 wiring).
    async fn fetch_vault(
        &self,
        vault: Address,
        at_block: Option<i64>,
    ) -> anyhow::Result<VaultMetadata> {
        let raw = self.fetch_raw_vault(vault).await?;

        let underlying_decimals = raw
            .token
            .decimals
            .ok_or_else(|| anyhow!("Yearn vault {vault} has no underlying decimals"))?;
        let share_decimals = raw
            .decimals
            .ok_or_else(|| anyhow!("Yearn vault {vault} has no share decimals"))?;
        let total_assets = parse_u256(raw.total_assets.as_deref(), "totalAssets", vault)?;
        let price_per_share = parse_u256(raw.price_per_share.as_deref(), "pricePerShare", vault)?;

        let total_supply = match at_block {
            Some(block_number) => self
                .fungible_assets
                .fetch_total_supply(vault, block_number)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch Yearn vault {vault} share supply at block {block_number} on chain {}",
                        self.chain_id
                    )
                })?,
            None => parse_u256(raw.total_supply.as_deref(), "totalSupply", vault)?,
        };

        Ok(VaultMetadata {
            address: raw.address,
            underlying: raw.token.address,
            underlying_decimals,
            share_decimals,
            total_assets,
            total_supply,
            price_per_share,
        })
    }

    async fn fetch_vault_usd_value(
        &self,
        vault: Address,
        _at_block: Option<i64>,
    ) -> anyhow::Result<f64> {
        let raw = self.fetch_raw_vault(vault).await?;
        raw.tvl
            .and_then(|tvl| tvl.total_assets)
            .ok_or_else(|| anyhow!("Yearn vault {vault} has no tvl.totalAssets"))
    }
}

fn parse_u256(raw: Option<&str>, field: &str, vault: Address) -> anyhow::Result<U256> {
    let raw = raw.ok_or_else(|| anyhow!("Yearn vault {vault} has no {field}"))?;
    raw.parse::<U256>()
        .with_context(|| format!("Could not parse Yearn vault {vault} {field} value `{raw}`"))
}
