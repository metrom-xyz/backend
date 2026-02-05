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
    traits::{DataSource, odyssey::OdysseyDataSource},
};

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
    strategy_id: Option<SerdeU256>,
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
            strategyId: $strategy_id,
            asset: $asset
        }
    )]
    positions: Vec<Position>,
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
        let strategy_id: U256 = strategy_id.try_into().unwrap();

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
                    strategy_id: Some(strategy_id.into()),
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
}
