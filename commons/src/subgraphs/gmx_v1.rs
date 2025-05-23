use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use alloy::{
    hex::ToHexExt,
    primitives::{utils::format_units, Address, Bytes, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{gmx_v1_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256},
    types::{
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        updates::{GmxV1SizeChangeEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use super::SortableUpdate;

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "Position")]
struct Position {
    id: SerdeBytes,
    owner: SerdeAddress,
    liquidity: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "Position")]
struct WrappedPositionOwner {
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    position: WrappedPositionOwner,
    delta: SerdeI256,
}

// size updates in range by collateral query structs

#[derive(QueryVariables, Debug)]
struct LiquidityChangesInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "Query",
    variables = "LiquidityChangesInRangeByCollateralVariables"
)]
struct LiquidityChangesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            position_: { collateral: $collateral },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
}

// positions at block by collateral query structs

#[derive(QueryVariables, Debug)]
struct PositionsByCollateralVariables {
    block: i32,
    page_size: i32,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    collateral: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "Query",
    variables = "PositionsByCollateralVariables"
)]
struct PositionsByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, liquidity_gt: $liquidity_gt, collateral: $collateral }
    )]
    positions: Vec<Position>,
}

// collaterals query struct

#[derive(Debug)]
pub struct PartiallyResolvedGmxV1Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub tvl: U256,
    pub usd_tvl: f64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateral {
    id: SerdeAddress,
    name: String,
    symbol: String,
    decimals: i32,
    tvl: SerdeU256,
    usd_tvl: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct CollateralsQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "Query",
    variables = "CollateralsQueryVariables"
)]
struct CollateralsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    collaterals: Vec<SubgraphCollateral>,
}

#[derive(QueryVariables, Debug)]
struct CollateralsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    id_in: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralsByAddressQueryVariables"
)]
struct CollateralsByAddressQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $id_in })]
    collaterals: Vec<SubgraphCollateral>,
}

pub struct GmxV1SubgraphClient {
    pub brand: String,
    client: SubgraphClient,
    page_size: usize,
}

impl GmxV1SubgraphClient {
    pub fn new(
        brand: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            brand,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }

    pub async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let subgraph_positions = self
                .client
                .query(PositionsByCollateralQuery::build(
                    PositionsByCollateralVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .in_current_span()
                .await?
                .positions;

            last_id = if subgraph_positions.len() < self.page_size {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                positions.push(BaseWeightedPosition {
                    id: subgraph_position.owner.0 .0.into(),
                    owner: subgraph_position.owner.0,
                    weight: subgraph_position.liquidity.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    pub async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<GmxV1SizeChangeEvent>>> {
        if to <= from {
            return Err(anyhow::anyhow!(
                "Invalid range given: to ({to}) is before or same as from ({from})"
            ));
        }

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let subgraph_updates = self
                .client
                .query(LiquidityChangesInRangeByCollateralQuery::build(
                    LiquidityChangesInRangeByCollateralVariables {
                        from,
                        to,
                        page_size: self.page_size as i32,
                        last_id: Some(last_id.clone().into()),
                        collateral: Some(collateral.encode_hex_with_prefix()),
                    },
                ))
                .in_current_span()
                .await?
                .liquidity_changes;

            last_id = if subgraph_updates.len() < self.page_size {
                Bytes::new()
            } else {
                subgraph_updates.last().unwrap().id.0.clone()
            };

            for update in subgraph_updates.into_iter() {
                updates.push(SortableUpdate {
                    id: update.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(update.timestamp.0)?,
                        event: GmxV1SizeChangeEvent {
                            owner: update.position.owner.0,
                            delta: update.delta.0,
                        },
                    },
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }

    pub async fn fetch_collaterals(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, PartiallyResolvedGmxV1Collateral>> {
        let mut collaterals = HashMap::new();
        let mut last_id = Address::ZERO;

        let id_in: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();

        loop {
            let subgraph_collaterals = if id_in.is_empty() {
                self.client
                    .query(CollateralsQuery::build(CollateralsQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_id: Some(last_id.into()),
                    }))
                    .await?
                    .collaterals
            } else {
                self.client
                    .query(CollateralsByAddressQuery::build(
                        CollateralsByAddressQueryVariables {
                            page_size: Some(self.page_size as i32),
                            last_id: Some(last_id.into()),
                            id_in: Some(id_in.clone()),
                        },
                    ))
                    .await?
                    .collaterals
            };

            last_id = if subgraph_collaterals.len() < self.page_size {
                Address::ZERO
            } else {
                subgraph_collaterals.last().unwrap().id.0
            };

            for subgraph_collateral in subgraph_collaterals.into_iter() {
                collaterals.insert(
                    subgraph_collateral.id.0,
                    PartiallyResolvedGmxV1Collateral {
                        symbol: subgraph_collateral.symbol,
                        name: subgraph_collateral.name,
                        decimals: subgraph_collateral.decimals,
                        tvl: subgraph_collateral.tvl.0,
                        usd_tvl: format_units(subgraph_collateral.usd_tvl.0, 18)?.parse()?,
                    },
                );
            }

            if last_id == Address::ZERO {
                break;
            }
        }

        Ok(collaterals)
    }
}
