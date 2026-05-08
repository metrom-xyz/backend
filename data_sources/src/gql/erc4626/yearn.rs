use std::collections::{HashMap, HashSet};

use alloy::hex::ToHexExt;
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::types::{address::Address, serde::SerdeU256};

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::yearn_kong_schema as schema,
    traits::{
        DataSource,
        erc4626::{Erc4626DataSource, Erc4626Vault},
    },
};

#[derive(QueryFragment, Debug)]
#[cynic(schema = "yearn-kong", graphql_type = "Erc20")]
struct AssetRow {
    address: Option<String>,
    decimals: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "yearn-kong", graphql_type = "SparklinePoint")]
struct TvlSparklinePoint {
    close: f64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "yearn-kong", graphql_type = "Vault")]
struct ApiErc4626Vault {
    address: Option<String>,
    name: Option<String>,
    symbol: Option<String>,
    asset: Option<AssetRow>,
    total_assets: Option<SerdeU256>,
    tvl: Option<TvlSparklinePoint>,
}

#[derive(QueryVariables, Debug)]
struct FetchErc4626VaultsVariables {
    chain_id: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "yearn-kong",
    graphql_type = "Query",
    variables = "FetchErc4626VaultsVariables"
)]
struct FetchErc4626VaultsQuery {
    #[arguments(chainId: $chain_id, erc4626: true, v3: true)]
    vaults: Option<Vec<Option<ApiErc4626Vault>>>,
}

#[derive(QueryVariables, Debug)]
struct FetchErc4626VaultsByAddressesVariables {
    chain_id: i32,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "yearn-kong",
    graphql_type = "Query",
    variables = "FetchErc4626VaultsByAddressesVariables"
)]
struct FetchErc4626VaultsByAddressesQuery {
    #[arguments(
        chainId: $chain_id,
        erc4626: true,
        v3: true,
        addresses: $addresses
    )]
    vaults: Option<Vec<Option<ApiErc4626Vault>>>,
}

pub struct YearnClient {
    chain_id: i32,
    client: GqlClient,
}

impl YearnClient {
    pub fn new(chain_id: i32, url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            chain_id,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for YearnClient {
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        Ok(true)
    }
}

#[async_trait::async_trait]
impl Erc4626DataSource for YearnClient {
    async fn fetch_vaults(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, Erc4626Vault>> {
        let raw = if addresses.is_empty() {
            self.client
                .query(FetchErc4626VaultsQuery::build(
                    FetchErc4626VaultsVariables {
                        chain_id: self.chain_id,
                    },
                ))
                .await
                .with_context(|| {
                    format!(
                        "Could not list Yearn vaults from Kong on chain {}",
                        self.chain_id
                    )
                })?
                .vaults
        } else {
            let addresses: Vec<String> = addresses
                .into_iter()
                .map(|address| address.encode_hex_with_prefix())
                .collect();

            self.client
                .query(FetchErc4626VaultsByAddressesQuery::build(
                    FetchErc4626VaultsByAddressesVariables {
                        chain_id: self.chain_id,
                        addresses: Some(addresses),
                    },
                ))
                .await
                .with_context(|| {
                    format!(
                        "Could not list Yearn vaults from Kong on chain {}",
                        self.chain_id
                    )
                })?
                .vaults
        }
        .unwrap_or_default();

        let mut out: HashMap<Address, Erc4626Vault> = HashMap::with_capacity(raw.len());
        for raw in raw.into_iter().flatten() {
            match into_vault(raw) {
                Ok(vault) => {
                    out.insert(vault.address, vault);
                }
                Err(err) => {
                    tracing::warn!(
                        "Ignoring Yearn vault in chain with id {}: {}",
                        self.chain_id,
                        err
                    );
                }
            }
        }

        Ok(out)
    }
}

fn into_vault(raw: ApiErc4626Vault) -> anyhow::Result<Erc4626Vault> {
    let address = raw.address.context("Yearn vault has no address")?;
    let address: Address = address
        .parse()
        .with_context(|| format!("Cannot convert Yearn vault address {address} to address"))?;
    let name = raw
        .name
        .with_context(|| format!("Yearn vault {address} has no name"))?;
    let symbol = raw
        .symbol
        .with_context(|| format!("Yearn vault {address} has no symbol"))?;

    let asset = raw
        .asset
        .with_context(|| format!("Yearn vault {address} has no asset"))?;
    let asset_address = asset
        .address
        .with_context(|| format!("Yearn vault {address} asset has no address"))?;
    let asset_address: Address = asset_address.parse().with_context(|| {
        format!("Cannot convert asset address {asset_address} to address for Yearn vault with address {address}")
    })?;
    let asset_decimals = asset
        .decimals
        .with_context(|| format!("Yearn vault {address} asset has no decimals"))?;

    let total_assets = raw
        .total_assets
        .map(|total_assets| total_assets.0)
        .with_context(|| format!("Yearn vault {address} asset has no total assets"))?;
    let usd_tvl = raw
        .tvl
        .map(|tvl| tvl.close)
        .with_context(|| format!("Yearn vault {address} asset has no TVL"))?;

    Ok(Erc4626Vault {
        address,
        name,
        symbol,
        asset: asset_address,
        asset_decimals,
        total_assets,
        usd_tvl,
    })
}
