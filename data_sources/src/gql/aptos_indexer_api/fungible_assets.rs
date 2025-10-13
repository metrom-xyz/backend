use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{U256, b256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::types::{
    address::{Address, B256Address},
    positions::BaseWeightedPosition,
};
use reqwest::header::{AUTHORIZATION, HeaderMap};

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::{
        PAGE_SIZE, aptos_indexer_api::utils::check_processor_ready,
        aptos_indexer_api_schema as schema,
    },
    traits::{DataSource, fungible_assets::FungibleAssetsDataSource},
};

pub static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 2] = [
    Address::B256(B256Address(b256!(
        "0000000000000000000000000000000000000000000000000000000000000000"
    ))),
    Address::B256(B256Address(b256!(
        "000000000000000000000000000000000000000000000000000000000000dead"
    ))),
];

// fungible asset balances query structs

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "current_fungible_asset_balances"
)]
struct CurrentFungibleAssetBalance {
    #[cynic(rename = "storage_id")]
    storage_id: String,
    #[cynic(rename = "owner_address")]
    owner_address: String,
    amount: u64,
}

#[derive(QueryVariables, Debug)]
struct CurrentFungibleAssetBalancesVariables {
    limit: i32,
    asset_type_v2s: Option<Vec<String>>,
    blacklisted_addresses: Option<Vec<String>>,
    last_storage_id: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "query_root",
    variables = "CurrentFungibleAssetBalancesVariables"
)]
struct CurrentFungibleAssetBalancesQuery {
    #[arguments(
        limit: $limit,
        order_by: { storage_id: asc },
        where: {
            storage_id: { _gt: $last_storage_id },
            asset_type_v2: { _in: $asset_type_v2s },
            owner_address: { _nin: $blacklisted_addresses },
            amount: { _gt: 0 }
        }
    )]
    #[cynic(rename = "current_fungible_asset_balances")]
    current_fungible_asset_balances: Vec<CurrentFungibleAssetBalance>,
}

// total supply query structs

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "current_fungible_asset_balances"
)]
struct CurrentFungibleAssetBlacklistedBalance {
    #[cynic(rename = "storage_id")]
    storage_id: String,
    #[cynic(rename = "asset_type_v2")]
    asset_type_v2: Option<String>,
    amount: u64,
}

#[derive(QueryVariables, Debug)]
struct CurrentFungibleAssetBlacklistedBalancesVariables {
    limit: i32,
    asset_type_v2s: Option<Vec<String>>,
    last_storage_id: String,
    blacklisted_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "query_root",
    variables = "CurrentFungibleAssetBlacklistedBalancesVariables"
)]
struct CurrentFungibleAssetBlacklistedBalancesQuery {
    #[arguments(
        limit: $limit,
        order_by: { storage_id: asc },
        where: {
            storage_id: { _gt: $last_storage_id },
            asset_type_v2: { _in: $asset_type_v2s },
            owner_address: { _in: $blacklisted_addresses },
            amount: { _gt: 0 }
        }
    )]
    #[cynic(rename = "current_fungible_asset_balances")]
    current_fungible_asset_balances: Vec<CurrentFungibleAssetBlacklistedBalance>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "aptos-indexer-api", graphql_type = "fungible_asset_metadata")]
struct CurrentFungibleAssetSupply {
    #[cynic(rename = "asset_type")]
    asset_type: String,
    #[cynic(rename = "supply_v2")]
    supply_v2: Option<u64>,
}

#[derive(QueryVariables, Debug)]
struct CurrentFungibleAssetSuppliesVariables {
    asset_type_v2s: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "query_root",
    variables = "CurrentFungibleAssetSuppliesVariables"
)]
struct CurrentFungibleAssetSuppliesQuery {
    #[arguments(where: { asset_type: { _in: $asset_type_v2s } })]
    #[cynic(rename = "fungible_asset_metadata")]
    fungible_asset_metadata: Vec<CurrentFungibleAssetSupply>,
}

pub struct AptosIndexerApiFungibleAssetsClient {
    client: GqlClient,
}

impl AptosIndexerApiFungibleAssetsClient {
    pub fn new(url: String, api_token: String) -> Result<Self, GqlClientError> {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(
            AUTHORIZATION,
            format!("Bearer {api_token}").parse().unwrap(),
        );

        Ok(Self {
            client: GqlClient::new_with_headers(url, default_headers)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for AptosIndexerApiFungibleAssetsClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_processor_ready(
            &self.client,
            timestamp,
            vec![
                "parquet_fungible_asset_processor.current_fungible_asset_balances",
                "parquet_fungible_asset_processor.fungible_asset_metadata",
            ],
        )
        .await
    }
}

#[async_trait::async_trait]
impl FungibleAssetsDataSource for AptosIndexerApiFungibleAssetsClient {
    async fn fetch_current_positions(
        &self,
        asset_addresses: Vec<Address>,
    ) -> anyhow::Result<Vec<BaseWeightedPosition>> {
        if asset_addresses.is_empty() {
            return Ok(vec![]);
        }

        let mut last_storage_id: String = "".into();

        let asset_type_v2s: Vec<String> = asset_addresses
            .clone()
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        let mut blacklisted_addresses = asset_addresses.clone();
        blacklisted_addresses.extend(DEFAULT_BLACKLISTED_ADDRESSES.into_iter());
        let blacklisted_addresses: Vec<String> = blacklisted_addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();

        let mut balances: HashMap<Address, U256> = HashMap::new();

        loop {
            let fetched_balances = self
                .client
                .query(CurrentFungibleAssetBalancesQuery::build(
                    CurrentFungibleAssetBalancesVariables {
                        limit: PAGE_SIZE as i32,
                        last_storage_id,
                        asset_type_v2s: Some(asset_type_v2s.clone()),
                        blacklisted_addresses: Some(blacklisted_addresses.clone()),
                    },
                ))
                .await?
                .current_fungible_asset_balances;

            last_storage_id = if fetched_balances.len() < PAGE_SIZE {
                "".into()
            } else {
                fetched_balances.last().unwrap().storage_id.clone()
            };

            for fetched_balance in fetched_balances.into_iter() {
                let owner_address: Address = fetched_balance
                    .owner_address
                    .parse()
                    .context("Could not parse balance's owner address")?;

                // we ignore balances held by one of the fungible assets themselves as
                // those are most likely staking
                if asset_addresses.contains(&owner_address) {
                    continue;
                }

                let amount: U256 = fetched_balance
                    .amount
                    .try_into()
                    .context("Could not convert balance's amount to U256")?;

                *balances.entry(owner_address).or_default() += amount;
            }

            if last_storage_id.is_empty() {
                break;
            }
        }

        let mut positions = vec![];
        for (address, balance) in balances {
            positions.push(BaseWeightedPosition::new_non_negative(
                address.into(),
                address,
                balance,
                None,
            ));
        }

        Ok(positions)
    }

    async fn fetch_total_supplies(
        &self,
        asset_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let mut total_supplies = HashMap::new();
        if asset_addresses.is_empty() {
            return Ok(total_supplies);
        }

        let mut last_storage_id: String = "".into();

        let asset_type_v2s: Vec<String> = asset_addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        let blacklisted_addresses: Vec<String> = DEFAULT_BLACKLISTED_ADDRESSES
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();

        // fetch blacklisted balances
        let mut blacklisted_balances: HashMap<Address, U256> = HashMap::new();
        loop {
            let balances = self
                .client
                .query(CurrentFungibleAssetBlacklistedBalancesQuery::build(
                    CurrentFungibleAssetBlacklistedBalancesVariables {
                        limit: PAGE_SIZE as i32,
                        last_storage_id,
                        asset_type_v2s: Some(asset_type_v2s.clone()),
                        blacklisted_addresses: Some(blacklisted_addresses.clone()),
                    },
                ))
                .await?
                .current_fungible_asset_balances;

            last_storage_id = if balances.len() < PAGE_SIZE {
                "".into()
            } else {
                balances.last().unwrap().storage_id.clone()
            };

            for balance in balances.into_iter() {
                let asset_address: Address = balance
                    .asset_type_v2
                    .context("Null asset type v2 found while fetching blacklisted fungible asset balances")?
                    .parse()
                    .context("Could not parse balance's asset address")?;

                let amount: U256 = balance
                    .amount
                    .try_into()
                    .context("Could not convert balance's amount to U256")?;

                *blacklisted_balances.entry(asset_address).or_default() += amount;
            }

            if last_storage_id.is_empty() {
                break;
            }
        }

        let fetched_supplies = self
            .client
            .query(CurrentFungibleAssetSuppliesQuery::build(
                CurrentFungibleAssetSuppliesVariables {
                    asset_type_v2s: Some(asset_type_v2s.clone()),
                },
            ))
            .await?
            .fungible_asset_metadata;

        for supply in fetched_supplies.into_iter() {
            let asset_address: Address = supply
                .asset_type
                .parse()
                .context("Could not parse asset address")?;

            let amount: U256 = supply
                .supply_v2
                .with_context(|| format!("No supply returned for asset {asset_address}"))?
                .try_into()
                .context("Could not convert asset's supply to U256")?;

            let blacklisted_amount = blacklisted_balances
                .remove(&asset_address)
                .unwrap_or_default();

            total_supplies.insert(asset_address, amount - blacklisted_amount);
        }

        Ok(total_supplies)
    }
}
