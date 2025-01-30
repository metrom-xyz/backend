use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, I256, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{
        liquity_v2_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use thiserror::Error;

use crate::{
    db::campaigns::{LiquityV2CollateralPosition, LiquityV2DebtPosition},
    types::{LiquityV2CollateralUpdate, LiquityV2DebtUpdate},
};

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct DebtPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    minted_debt: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct DebtChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "MintedDebtChangeEvent")]
struct DebtChangeEvent {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    trove: DebtChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct WrappedCollateralAddress {
    id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct CollateralPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    collateral: WrappedCollateralAddress,
    tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct CollateralChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    collateral: WrappedCollateralAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "CollateralChangeEvent")]
struct CollateralChangeEvent {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    trove: CollateralChangeEventPosition,
}

// debt positions at block (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct DebtPositionsVariables {
    block: i32,
    page_size: i32,
    minted_debt_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "DebtPositionsVariables"
)]
struct DebtPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, mintedDebt_gt: $minted_debt_gt }
    )]
    troves: Vec<DebtPosition>,
}

// debt positions at block by collateral query struct

#[derive(QueryVariables, Debug)]
struct DebtPositionsByCollateralVariables {
    block: i32,
    page_size: i32,
    minted_debt_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    collateral_in: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "DebtPositionsByCollateralVariables"
)]
struct DebtPositionsByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, mintedDebt_gt: $minted_debt_gt, collateral_in: $collateral_in }
    )]
    troves: Vec<DebtPosition>,
}

// debt updates in range (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct DebtEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "DebtEventsInRangeVariables"
)]
struct DebtEventsInRangeQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, timestamp_gt: $from, timestamp_lte: $to })]
    minted_debt_change_events: Vec<DebtChangeEvent>,
}

// debt updates in range (with collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct DebtEventsInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
    collateral_in: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "DebtEventsInRangeByCollateralVariables"
)]
struct DebtEventsInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            trove_: { collateral_in: $collateral_in },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    minted_debt_change_events: Vec<DebtChangeEvent>,
}

// collateral positions at block (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct CollateralPositionsVariables {
    block: i32,
    page_size: i32,
    tvl_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralPositionsVariables"
)]
struct CollateralPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt }
    )]
    troves: Vec<CollateralPosition>,
}

// debt positions at block by collateral query struct

#[derive(QueryVariables, Debug)]
struct CollateralPositionsByCollateralVariables {
    block: i32,
    page_size: i32,
    tvl_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
    collateral_in: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralPositionsByCollateralVariables"
)]
struct CollateralPositionsByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt, collateral_in: $collateral_in }
    )]
    troves: Vec<CollateralPosition>,
}

// collateral updates in range (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct CollateralEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralEventsInRangeVariables"
)]
struct CollateralEventsInRangeQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, timestamp_gt: $from, timestamp_lte: $to })]
    collateral_change_events: Vec<CollateralChangeEvent>,
}

// debt updates in range (with collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct CollateralEventsInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
    collateral_in: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralEventsInRangeByCollateralVariables"
)]
struct CollateralEventsInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            trove_: { collateral_in: $collateral_in },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    collateral_change_events: Vec<CollateralChangeEvent>,
}

pub struct SortableDebtUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub owner: Address,
    pub delta: I256,
}

pub struct SortableCollateralUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub owner: Address,
    pub collateral: Address,
    pub delta: I256,
}

#[derive(Error, Debug)]
pub enum FetchLiquityV2PositionsAtBlockError {
    #[error("Could not convert block number {0} to i32")]
    ConvertBlockNumber(U256),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

#[derive(Error, Debug)]
pub enum FetchUpdatesInRangeError {
    #[error("Invalid time range given: {0} comes before or is the same as {1}")]
    InvalidRange(NaiveDateTime, NaiveDateTime),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Error while converting update timestamp to date")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
    #[error("Uknown pool update encountered")]
    UnknownUpdate,
}

pub struct LiquityV2SubgraphClient(SubgraphClient);

impl LiquityV2SubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }

    pub async fn fetch_debt_positions_at_block(
        &self,
        block_number: i64,
        collaterals: Vec<Address>,
    ) -> Result<Vec<LiquityV2DebtPosition>, FetchLiquityV2PositionsAtBlockError> {
        let mut last_id = Bytes::new();

        let collateral_in: Vec<String> = collaterals
            .into_iter()
            .map(|collateral| collateral.encode_hex_with_prefix())
            .collect();

        let mut positions = vec![];
        loop {
            let subgraph_positions = if collateral_in.is_empty() {
                self.0
                    .query(DebtPositionsQuery::build(DebtPositionsVariables {
                        block: block_number as i32,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(last_id.into()),
                        minted_debt_gt: Some(U256::ZERO.into()),
                    }))
                    .await
                    .map_err(FetchLiquityV2PositionsAtBlockError::Query)?
                    .troves
            } else {
                self.0
                    .query(DebtPositionsByCollateralQuery::build(
                        DebtPositionsByCollateralVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.into()),
                            minted_debt_gt: Some(U256::ZERO.into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchLiquityV2PositionsAtBlockError::Query)?
                    .troves
            };

            last_id = if subgraph_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                positions.push(LiquityV2DebtPosition {
                    id: subgraph_position.id.0,
                    owner: subgraph_position.owner.0,
                    debt: subgraph_position.minted_debt.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    pub async fn fetch_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collaterals: Vec<Address>,
    ) -> Result<Vec<LiquityV2DebtUpdate>, FetchUpdatesInRangeError> {
        if to <= from {
            return Err(FetchUpdatesInRangeError::InvalidRange(to, from));
        }

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));
        let collateral_in: Vec<String> = collaterals
            .into_iter()
            .map(|collateral| collateral.encode_hex_with_prefix())
            .collect();

        let mut last_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = if collateral_in.is_empty() {
                self.0
                    .query(DebtEventsInRangeQuery::build(DebtEventsInRangeVariables {
                        from,
                        to,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(last_id.clone().into()),
                    }))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?
                    .minted_debt_change_events
            } else {
                self.0
                    .query(DebtEventsInRangeByCollateralQuery::build(
                        DebtEventsInRangeByCollateralVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.clone().into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?
                    .minted_debt_change_events
            };

            last_id = if response.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                response.last().unwrap().id.0.clone()
            };

            for debt_change in response.into_iter() {
                updates.push(SortableDebtUpdate {
                    id: debt_change.id.0,
                    timestamp: u256_to_naive_date_time(debt_change.timestamp.0)
                        .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                    position_id: debt_change.trove.id.0,
                    owner: debt_change.trove.owner.0,
                    delta: debt_change.delta.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|update| LiquityV2DebtUpdate {
                timestamp: update.timestamp,
                id: update.id,
                owner: update.owner,
                delta: update.delta,
            })
            .collect())
    }

    pub async fn fetch_collateral_positions_at_block(
        &self,
        block_number: i64,
        collaterals: Vec<Address>,
    ) -> Result<Vec<LiquityV2CollateralPosition>, FetchLiquityV2PositionsAtBlockError> {
        let mut last_id = Bytes::new();

        let collateral_in: Vec<String> = collaterals
            .into_iter()
            .map(|collateral| collateral.encode_hex_with_prefix())
            .collect();

        let mut positions = vec![];
        loop {
            let subgraph_positions = if collateral_in.is_empty() {
                self.0
                    .query(CollateralPositionsQuery::build(
                        CollateralPositionsVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.into()),
                            tvl_gt: Some(U256::ZERO.into()),
                        },
                    ))
                    .await
                    .map_err(FetchLiquityV2PositionsAtBlockError::Query)?
                    .troves
            } else {
                self.0
                    .query(CollateralPositionsByCollateralQuery::build(
                        CollateralPositionsByCollateralVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.into()),
                            tvl_gt: Some(U256::ZERO.into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchLiquityV2PositionsAtBlockError::Query)?
                    .troves
            };

            last_id = if subgraph_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                positions.push(LiquityV2CollateralPosition {
                    id: subgraph_position.id.0,
                    owner: subgraph_position.owner.0,
                    token_address: subgraph_position.collateral.id.0,
                    deposited: subgraph_position.tvl.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    pub async fn fetch_collateral_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collaterals: Vec<Address>,
    ) -> Result<Vec<LiquityV2CollateralUpdate>, FetchUpdatesInRangeError> {
        if to <= from {
            return Err(FetchUpdatesInRangeError::InvalidRange(to, from));
        }

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));
        let collateral_in: Vec<String> = collaterals
            .into_iter()
            .map(|collateral| collateral.encode_hex_with_prefix())
            .collect();

        let mut last_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = if collateral_in.is_empty() {
                self.0
                    .query(CollateralEventsInRangeQuery::build(
                        CollateralEventsInRangeVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.clone().into()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?
                    .collateral_change_events
            } else {
                self.0
                    .query(CollateralEventsInRangeByCollateralQuery::build(
                        CollateralEventsInRangeByCollateralVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.clone().into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?
                    .collateral_change_events
            };

            last_id = if response.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                response.last().unwrap().id.0.clone()
            };

            for collateral_change in response.into_iter() {
                updates.push(SortableCollateralUpdate {
                    id: collateral_change.id.0,
                    timestamp: u256_to_naive_date_time(collateral_change.timestamp.0)
                        .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                    position_id: collateral_change.trove.id.0,
                    owner: collateral_change.trove.owner.0,
                    collateral: collateral_change.trove.collateral.id.0,
                    delta: collateral_change.delta.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|update| LiquityV2CollateralUpdate {
                timestamp: update.timestamp,
                id: update.id,
                owner: update.owner,
                collateral: update.collateral,
                delta: update.delta,
            })
            .collect())
    }
}
