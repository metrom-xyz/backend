use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::types::{address::Address, positions::BaseWeightedPosition};
use reqwest::header::{AUTHORIZATION, HeaderMap};
use tracing::Instrument;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::{
        PAGE_SIZE, aptos_indexer_api::utils::check_processor_ready,
        aptos_indexer_api_schema as schema,
    },
    traits::{DataSource, fungible_assets::FungibleAssetsDataSource},
};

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
            amount: { _gt: 0 }
        }
    )]
    #[cynic(rename = "current_fungible_asset_balances")]
    current_fungible_asset_balances: Vec<CurrentFungibleAssetBalance>,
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
            "parquet_fungible_asset_processor.current_fungible_asset_balances",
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
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();

        let mut positions = vec![];

        loop {
            let balances = self
                .client
                .query(CurrentFungibleAssetBalancesQuery::build(
                    CurrentFungibleAssetBalancesVariables {
                        limit: PAGE_SIZE as i32,
                        last_storage_id: last_storage_id,
                        asset_type_v2s: Some(asset_type_v2s.clone()),
                    },
                ))
                .in_current_span()
                .await?
                .current_fungible_asset_balances;

            last_storage_id = if balances.len() < PAGE_SIZE {
                "".into()
            } else {
                balances.last().unwrap().storage_id.clone()
            };

            for balance in balances.into_iter() {
                let owner_address: Address = balance
                    .owner_address
                    .parse()
                    .context("Could not parse balance's owner address")?;

                let amount: U256 = balance
                    .amount
                    .try_into()
                    .context("Could not convert balance's amount to U256")?;

                positions.push(BaseWeightedPosition::new_non_negative(
                    owner_address.into(),
                    owner_address,
                    amount,
                    None,
                ));
            }

            if last_storage_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }
}
