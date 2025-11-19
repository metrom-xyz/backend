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
    serde::SerdeU256Native,
};

use crate::{
    gql::{
        PAGE_SIZE,
        aptos_indexer_api::{AptosIndexerApiClient, utils::check_processor_ready},
        aptos_indexer_api_schema as schema,
    },
    traits::{
        DataSource,
        fungible_assets::{FungibleAssetsDataSource, FungibleAssetsPosition},
    },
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
    #[cynic(rename = "owner_address")]
    owner_address: String,
    amount: SerdeU256Native,
}

#[derive(QueryVariables, Debug)]
struct CurrentFungibleAssetBalancesVariables {
    limit: i32,
    offset: i32,
    asset_type_v2: Option<String>,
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
        offset: $offset,
        order_by: { storage_id: asc },
        where: { asset_type_v2: { _eq: $asset_type_v2 }, amount: { _gt: 0u64 } }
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
    amount: SerdeU256Native,
}

#[derive(QueryVariables, Debug)]
struct CurrentFungibleAssetBlacklistedBalancesVariables {
    limit: i32,
    asset_type_v2: Option<String>,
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
            asset_type_v2: { _eq: $asset_type_v2 },
            owner_address: { _in: $blacklisted_addresses },
            amount: { _gt: 0u64 }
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
    supply_v2: Option<SerdeU256Native>,
}

#[derive(QueryVariables, Debug)]
struct CurrentFungibleAssetSuppliesVariables {
    asset_type_v2: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "query_root",
    variables = "CurrentFungibleAssetSuppliesVariables"
)]
struct CurrentFungibleAssetSuppliesQuery {
    #[arguments(where: { asset_type: { _eq: $asset_type_v2 } })]
    #[cynic(rename = "fungible_asset_metadata")]
    fungible_asset_metadata: Vec<CurrentFungibleAssetSupply>,
}

#[async_trait::async_trait]
impl DataSource for AptosIndexerApiClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_processor_ready(&self.client, timestamp, vec!["fungible_asset_processor"]).await
    }
}

#[async_trait::async_trait]
impl FungibleAssetsDataSource for AptosIndexerApiClient {
    async fn fetch_current_positions(
        &self,
        asset: Address,
    ) -> anyhow::Result<HashMap<Address, FungibleAssetsPosition>> {
        let asset_type_v2: String = asset.encode_hex_with_prefix();

        let mut positions: HashMap<Address, FungibleAssetsPosition> = HashMap::new();

        let mut page_index = 0;
        loop {
            let fetched_balances = self
                .client
                .query(CurrentFungibleAssetBalancesQuery::build(
                    CurrentFungibleAssetBalancesVariables {
                        limit: PAGE_SIZE as i32,
                        offset: page_index * PAGE_SIZE as i32,
                        asset_type_v2: Some(asset_type_v2.clone()),
                    },
                ))
                .await?
                .current_fungible_asset_balances;

            let should_break = fetched_balances.len() < PAGE_SIZE;

            for fetched_balance in fetched_balances.into_iter() {
                let owner_address: Address = fetched_balance
                    .owner_address
                    .parse()
                    .context("Could not parse balance's owner address")?;

                // we ignore balances held by the fungible asset itself too
                if DEFAULT_BLACKLISTED_ADDRESSES.contains(&owner_address) || asset == owner_address
                {
                    continue;
                }

                let amount: U256 = fetched_balance
                    .amount
                    .0
                    .try_into()
                    .context("Could not convert balance's amount to U256")?;

                positions
                    .entry(owner_address)
                    .or_insert_with(|| FungibleAssetsPosition {
                        is_contract: false,
                        balance: U256::ZERO,
                    })
                    .balance += amount;
            }

            if should_break {
                break;
            }

            page_index += 1;
        }

        Ok(positions)
    }

    async fn fetch_total_supply(&self, asset: Address) -> anyhow::Result<U256> {
        let mut last_storage_id: String = "".into();

        let asset_type_v2 = asset.encode_hex_with_prefix();
        let blacklisted_addresses: Vec<String> = DEFAULT_BLACKLISTED_ADDRESSES
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();

        let mut blacklisted_balance = U256::ZERO;
        loop {
            let balances = self
                .client
                .query(CurrentFungibleAssetBlacklistedBalancesQuery::build(
                    CurrentFungibleAssetBlacklistedBalancesVariables {
                        limit: PAGE_SIZE as i32,
                        last_storage_id,
                        asset_type_v2: Some(asset_type_v2.clone()),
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
                let amount: U256 = balance
                    .amount
                    .0
                    .try_into()
                    .context("Could not convert balance's amount to U256")?;

                blacklisted_balance += amount;
            }

            if last_storage_id.is_empty() {
                break;
            }
        }

        let fetched_supply = self
            .client
            .query(CurrentFungibleAssetSuppliesQuery::build(
                CurrentFungibleAssetSuppliesVariables {
                    asset_type_v2: Some(asset_type_v2.clone()),
                },
            ))
            .await?;
        let fetched_supply = fetched_supply
            .fungible_asset_metadata
            .first()
            .with_context(|| format!("Could not fetch supply for asset {asset_type_v2}"))?;

        let asset_address: Address = fetched_supply
            .asset_type
            .parse()
            .context("Could not parse asset address")?;

        let amount: U256 = fetched_supply
            .supply_v2
            .with_context(|| format!("No supply returned for asset {asset_address}"))?
            .0
            .try_into()
            .context("Could not convert asset's supply to U256")?;

        Ok(amount - blacklisted_balance)
    }
}

#[cfg(test)]
mod test {
    use cynic::GraphQlResponse;
    use serde_json::json;

    use super::*;

    #[test]
    pub fn test_deser_numeric() {
        let json = json!({
            "data": {
                "fungible_asset_metadata": [
                    {
                        "asset_type":"0x000000000000000000000000000000000000000000000000000000000000000a",
                        "supply_v2": 2925315509213196u128
                    }
                ]
            }
        })
        .to_string();
        let deser: GraphQlResponse<CurrentFungibleAssetSuppliesQuery> =
            serde_json::from_str(&json).unwrap();
        let data = deser.data.unwrap();
        assert_eq!(data.fungible_asset_metadata.len(), 1);
        let data = data.fungible_asset_metadata.first().unwrap();
        assert_eq!(
            data.asset_type,
            "0x000000000000000000000000000000000000000000000000000000000000000a"
        );
        assert_eq!(
            data.supply_v2.unwrap().0,
            "2925315509213196".parse::<U256>().unwrap()
        );
    }
}
