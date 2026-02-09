use std::collections::{HashMap, HashSet};

use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::types::{
    address::Address,
    positions::{BaseWeightedPosition, BaseWeightedPositions},
    serde::{SerdeAddress, SerdeBytes, SerdeU256},
};

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::{PAGE_SIZE, odyssey_subgraph_schema as schema, utils::check_subgraph_ready},
    traits::{
        DataSource,
        odyssey::{OdysseyDataSource, OdysseyStrategyAsset},
    },
};

// positions

#[derive(QueryFragment, Debug)]
#[cynic(schema = "odyssey-subgraph", graphql_type = "Position")]
struct Position {
    id: SerdeBytes,
    owner: SerdeAddress,
    total_deposited: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PositionsVariables {
    block: i32,
    page_size: i32,
    total_deposited_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    strategy: Option<i32>,
    asset: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "odyssey-subgraph",
    graphql_type = "Query",
    variables = "PositionsVariables"
)]
struct PositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: {
            id_gt: $last_id,
            totalDeposited_gt: $total_deposited_gt,
            strategy: $strategy,
            asset: $asset
        }
    )]
    positions: Vec<Position>,
}

// all strategy assets

#[derive(QueryFragment, Debug)]
#[cynic(schema = "odyssey-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    name: String,
    symbol: String,
    decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "odyssey-subgraph", graphql_type = "StrategyAsset")]
struct StrategyAsset {
    id: SerdeBytes,
    asset: Token,
    total_allocated: SerdeU256,
    total_deposited: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct StrategyAssetsVariables {
    page_size: i32,
    last_id: Option<SerdeBytes>,
    strategy: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "odyssey-subgraph",
    graphql_type = "Query",
    variables = "StrategyAssetsVariables"
)]
struct StrategyAssetsQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, strategy: $strategy }
    )]
    strategy_assets: Vec<StrategyAsset>,
}

// filtered strategy assets

#[derive(QueryVariables, Debug)]
struct FilteredStrategyAssetsVariables {
    page_size: i32,
    last_id: Option<SerdeBytes>,
    strategy: Option<i32>,
    asset_in: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "odyssey-subgraph",
    graphql_type = "Query",
    variables = "FilteredStrategyAssetsVariables"
)]
struct FilteredStrategyAssetsQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, strategy: $strategy, asset_in: $asset_in }
    )]
    strategy_assets: Vec<StrategyAsset>,
}

pub struct OdysseySubgraphClient {
    client: GqlClient,
}

impl OdysseySubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for OdysseySubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

#[async_trait::async_trait]
impl OdysseyDataSource for OdysseySubgraphClient {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        strategy_id: i32,
        asset: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let subgraph_positions = self
                .client
                .query(PositionsQuery::build(PositionsVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    last_id: Some(last_id.into()),
                    total_deposited_gt: Some(U256::ZERO.into()),
                    strategy: Some(strategy_id),
                    asset: Some(asset.encode_hex_with_prefix()),
                }))
                .await?
                .positions;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                positions.push(BaseWeightedPosition::new_non_negative(
                    subgraph_position.id.0,
                    subgraph_position.owner.0,
                    subgraph_position.total_deposited.0,
                    None,
                ));
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    async fn fetch_strategy_assets(
        &self,
        strategy_id: i32,
        assets: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, OdysseyStrategyAsset>> {
        let mut out: HashMap<Address, OdysseyStrategyAsset> = HashMap::new();
        let mut last_id = Bytes::new();

        let asset_in: Vec<String> = assets
            .into_iter()
            .map(|asset| asset.encode_hex_with_prefix())
            .collect();

        loop {
            let subgraph_strategy_assets = if asset_in.is_empty() {
                self.client
                    .query(StrategyAssetsQuery::build(StrategyAssetsVariables {
                        page_size: PAGE_SIZE as i32,
                        last_id: Some(last_id.into()),
                        strategy: Some(strategy_id),
                    }))
                    .await?
                    .strategy_assets
            } else {
                self.client
                    .query(FilteredStrategyAssetsQuery::build(
                        FilteredStrategyAssetsVariables {
                            page_size: PAGE_SIZE as i32,
                            last_id: Some(last_id.into()),
                            strategy: Some(strategy_id),
                            asset_in: Some(asset_in.clone()),
                        },
                    ))
                    .await?
                    .strategy_assets
            };

            last_id = if subgraph_strategy_assets.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                subgraph_strategy_assets.last().unwrap().id.0.clone()
            };

            for subgraph_strategy_asset in subgraph_strategy_assets {
                out.insert(
                    subgraph_strategy_asset.asset.id.0,
                    OdysseyStrategyAsset {
                        symbol: subgraph_strategy_asset.asset.symbol,
                        name: subgraph_strategy_asset.asset.name,
                        decimals: subgraph_strategy_asset.asset.decimals,
                        total_allocated: subgraph_strategy_asset.total_allocated.0,
                        total_deposited: subgraph_strategy_asset.total_deposited.0,
                    },
                );
            }

            if last_id == Bytes::new() {
                break;
            }
        }

        Ok(out)
    }
}
