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
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    types::{
        positions::{LiquityV2CollateralPosition, LiquityV2DebtPosition},
        updates::{
            LiquityV2CollateralUpdate, LiquityV2CollateralUpdatePayload, LiquityV2MintedDebtUpdate,
            LiquityV2MintedDebtUpdatePayload, LiquityV2StabilityPoolUpdate,
        },
    },
};

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct MintedDebtTrove {
    id: SerdeBytes,
    owner: SerdeAddress,
    minted_debt: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct WrappedTroveOwnerAndId {
    id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "MintedDebtChange")]
struct MintedDebtChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    trove: WrappedTroveOwnerAndId,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct WrappedTroveId {
    id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "TroveTransfer")]
struct TroveTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    trove: WrappedTroveId,
    to: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct WrappedCollateralAddress {
    id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct CollateralTrove {
    id: SerdeBytes,
    owner: SerdeAddress,
    collateral: WrappedCollateralAddress,
    tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Trove")]
struct CollateralChangeTrove {
    id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "CollateralChange")]
struct CollateralChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    trove: CollateralChangeTrove,
    collateral: WrappedCollateralAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "StabilityPoolPosition")]
struct StabilityPoolPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "StabilityPoolPosition")]
struct StabilityPoolDebtChangePosition {
    id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "StabilityPoolDebtChange"
)]
struct StabilityPoolDebtChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    position: StabilityPoolDebtChangePosition,
    delta: SerdeI256,
}

// minted debt troves at block (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct MintedDebtTrovesVariables {
    block: i32,
    page_size: i32,
    minted_debt_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "MintedDebtTrovesVariables"
)]
struct MintedDebtTrovesQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, mintedDebt_gt: $minted_debt_gt }
    )]
    troves: Vec<MintedDebtTrove>,
}

// minted debt troves at block by collateral query struct

#[derive(QueryVariables, Debug)]
struct MintedDebtTrovesByCollateralVariables {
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
    variables = "MintedDebtTrovesByCollateralVariables"
)]
struct MintedDebtTrovesByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, mintedDebt_gt: $minted_debt_gt, collateral_in: $collateral_in }
    )]
    troves: Vec<MintedDebtTrove>,
}

// minted debt updates in range (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct MintedDebtUpdatesInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_minted_debt_change_id: Option<SerdeBytes>,
    last_trove_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "MintedDebtUpdatesInRangeVariables"
)]
struct MintedDebtUpdatesInRangeQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_minted_debt_change_id, timestamp_gt: $from, timestamp_lte: $to })]
    minted_debt_changes: Vec<MintedDebtChange>,
    #[arguments(first: $page_size, where: { id_gt: $last_trove_transfer_id, timestamp_gt: $from, timestamp_lte: $to })]
    trove_transfers: Vec<TroveTransfer>,
}

// minted debt updates in range (with collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct MintedDebtChangesInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_minted_debt_change_id: Option<SerdeBytes>,
    last_trove_transfer_id: Option<SerdeBytes>,
    collateral_in: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "MintedDebtChangesInRangeByCollateralVariables"
)]
struct MintedDebtChangesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_minted_debt_change_id,
            collateral_in: $collateral_in,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    minted_debt_changes: Vec<MintedDebtChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_trove_transfer_id,
            trove_: { collateral_in: $collateral_in },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    trove_transfers: Vec<TroveTransfer>,
}

// collateral troves at block (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct CollateralTrovesVariables {
    block: i32,
    page_size: i32,
    tvl_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralTrovesVariables"
)]
struct CollateralTrovesQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt }
    )]
    troves: Vec<CollateralTrove>,
}

// collateral troves at block by collateral query struct

#[derive(QueryVariables, Debug)]
struct CollateralTrovesByCollateralVariables {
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
    variables = "CollateralTrovesByCollateralVariables"
)]
struct CollateralTrovesByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt, collateral_in: $collateral_in }
    )]
    troves: Vec<CollateralTrove>,
}

// collateral updates in range (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct CollateralUpdatesInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_collateral_change_id: Option<SerdeBytes>,
    last_trove_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralUpdatesInRangeVariables"
)]
struct CollateralUpdatesInRangeQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_collateral_change_id, timestamp_gt: $from, timestamp_lte: $to })]
    collateral_changes: Vec<CollateralChange>,
    #[arguments(first: $page_size, where: { id_gt: $last_trove_transfer_id, timestamp_gt: $from, timestamp_lte: $to })]
    trove_transfers: Vec<TroveTransfer>,
}

// debt updates in range (with collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct CollateralUpdatesInRangeByCollateralVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_collateral_change_id: Option<SerdeBytes>,
    last_trove_transfer_id: Option<SerdeBytes>,
    collateral_in: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralUpdatesInRangeByCollateralVariables"
)]
struct CollateralUpdatesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_collateral_change_id,
            collateral_in: $collateral_in,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    collateral_changes: Vec<CollateralChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_trove_transfer_id,
            trove_: { collateral_in: $collateral_in },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    trove_transfers: Vec<TroveTransfer>,
}

// stability pool positions at block (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct StabilityPoolPositionsVariables {
    block: i32,
    page_size: i32,
    tvl_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolPositionsVariables"
)]
struct StabilityPoolPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt }
    )]
    stability_pool_positions: Vec<StabilityPoolPosition>,
}

// stability pool positions at block by collateral query struct

#[derive(QueryVariables, Debug)]
struct StabilityPoolPositionsByCollateralVariables {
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
    variables = "StabilityPoolPositionsByCollateralVariables"
)]
struct StabilityPoolPositionsByCollateralQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt, collateral_in: $collateral_in }
    )]
    stability_pool_positions: Vec<StabilityPoolPosition>,
}

// debt updates in range (no collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct StabilityPoolDebtUpdatesInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolDebtUpdatesInRangeVariables"
)]
struct StabilityPoolDebtUpdatesInRangeQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, timestamp_gt: $from, timestamp_lte: $to })]
    stability_pool_debt_changes: Vec<StabilityPoolDebtChange>,
}

// debt updates in range (with collateral filter) query struct

#[derive(QueryVariables, Debug)]
struct StabilityPoolDebtUpdatesInRangeByCollateralVariables {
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
    variables = "StabilityPoolDebtUpdatesInRangeByCollateralVariables"
)]
struct StabilityPoolDebtUpdatesInRangeByCollateralQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            collateral_in: $collateral_in,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    stability_pool_debt_changes: Vec<StabilityPoolDebtChange>,
}

pub struct SortableMintedDebtUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub payload: LiquityV2MintedDebtUpdatePayload,
}

pub struct SortableCollateralUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub payload: LiquityV2CollateralUpdatePayload,
}

pub struct SortableStabilityPoolUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub owner: Address,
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

    pub async fn fetch_minted_debt_positions_at_block(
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
                    .query(MintedDebtTrovesQuery::build(MintedDebtTrovesVariables {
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
                    .query(MintedDebtTrovesByCollateralQuery::build(
                        MintedDebtTrovesByCollateralVariables {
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

    pub async fn fetch_minted_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collaterals: Vec<Address>,
    ) -> Result<Vec<LiquityV2MintedDebtUpdate>, FetchUpdatesInRangeError> {
        if to <= from {
            return Err(FetchUpdatesInRangeError::InvalidRange(to, from));
        }

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));
        let collateral_in: Vec<String> = collaterals
            .into_iter()
            .map(|collateral| collateral.encode_hex_with_prefix())
            .collect();
        const PAGE_SIZE: i32 = SUBGRAPH_PAGE_SIZE / 2;

        let mut last_minted_debt_change_id = Bytes::new();
        let mut last_trove_transfer_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let (minted_debt_changes, trove_transfers) = if collateral_in.is_empty() {
                let response = self
                    .0
                    .query(MintedDebtUpdatesInRangeQuery::build(
                        MintedDebtUpdatesInRangeVariables {
                            from,
                            to,
                            page_size: PAGE_SIZE,
                            last_minted_debt_change_id: Some(
                                last_minted_debt_change_id.clone().into(),
                            ),
                            last_trove_transfer_id: Some(last_trove_transfer_id.clone().into()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?;
                (response.minted_debt_changes, response.trove_transfers)
            } else {
                let response = self
                    .0
                    .query(MintedDebtChangesInRangeByCollateralQuery::build(
                        MintedDebtChangesInRangeByCollateralVariables {
                            from,
                            to,
                            page_size: PAGE_SIZE,
                            last_minted_debt_change_id: Some(
                                last_minted_debt_change_id.clone().into(),
                            ),
                            last_trove_transfer_id: Some(last_trove_transfer_id.clone().into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?;
                (response.minted_debt_changes, response.trove_transfers)
            };

            if let Some(last) = minted_debt_changes.last() {
                last_minted_debt_change_id = last.id.0.clone();
            }
            if let Some(last) = trove_transfers.last() {
                last_trove_transfer_id = last.id.0.clone();
            }

            let should_break = minted_debt_changes.len() < PAGE_SIZE as usize
                && trove_transfers.len() < PAGE_SIZE as usize;

            for minted_debt_change in minted_debt_changes.into_iter() {
                updates.push(SortableMintedDebtUpdate {
                    id: minted_debt_change.id.0,
                    position_id: minted_debt_change.trove.id.0,
                    timestamp: u256_to_naive_date_time(minted_debt_change.timestamp.0)
                        .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                    payload: LiquityV2MintedDebtUpdatePayload::DebtChange {
                        owner: minted_debt_change.trove.owner.0,
                        delta: minted_debt_change.delta.0,
                    },
                });
            }

            for trove_transfer in trove_transfers.into_iter() {
                updates.push(SortableMintedDebtUpdate {
                    id: trove_transfer.id.0,
                    position_id: trove_transfer.trove.id.0,
                    timestamp: u256_to_naive_date_time(trove_transfer.timestamp.0)
                        .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                    payload: LiquityV2MintedDebtUpdatePayload::TroveTransfer {
                        to: trove_transfer.to.0,
                    },
                });
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|update| LiquityV2MintedDebtUpdate {
                timestamp: update.timestamp,
                position_id: update.position_id,
                payload: update.payload,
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
                    .query(CollateralTrovesQuery::build(CollateralTrovesVariables {
                        block: block_number as i32,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(last_id.into()),
                        tvl_gt: Some(U256::ZERO.into()),
                    }))
                    .await
                    .map_err(FetchLiquityV2PositionsAtBlockError::Query)?
                    .troves
            } else {
                self.0
                    .query(CollateralTrovesByCollateralQuery::build(
                        CollateralTrovesByCollateralVariables {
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

        let mut last_collateral_change_id = Bytes::new();
        let mut last_trove_transfer_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let (collateral_changes, trove_transfers) = if collateral_in.is_empty() {
                let response = self
                    .0
                    .query(CollateralUpdatesInRangeQuery::build(
                        CollateralUpdatesInRangeVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_collateral_change_id: Some(
                                last_collateral_change_id.clone().into(),
                            ),
                            last_trove_transfer_id: Some(last_trove_transfer_id.clone().into()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?;
                (response.collateral_changes, response.trove_transfers)
            } else {
                let response = self
                    .0
                    .query(CollateralUpdatesInRangeByCollateralQuery::build(
                        CollateralUpdatesInRangeByCollateralVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_collateral_change_id: Some(
                                last_collateral_change_id.clone().into(),
                            ),
                            last_trove_transfer_id: Some(last_trove_transfer_id.clone().into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?;
                (response.collateral_changes, response.trove_transfers)
            };

            if let Some(last) = collateral_changes.last() {
                last_collateral_change_id = last.id.0.clone();
            }
            if let Some(last) = trove_transfers.last() {
                last_trove_transfer_id = last.id.0.clone();
            }

            let should_break = collateral_changes.len() < SUBGRAPH_PAGE_SIZE as usize
                && trove_transfers.len() < SUBGRAPH_PAGE_SIZE as usize;

            for collateral_change in collateral_changes.into_iter() {
                updates.push(SortableCollateralUpdate {
                    id: collateral_change.id.0,
                    timestamp: u256_to_naive_date_time(collateral_change.timestamp.0)
                        .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                    position_id: collateral_change.trove.id.0,
                    payload: LiquityV2CollateralUpdatePayload::CollateralChange {
                        owner: collateral_change.trove.owner.0,
                        collateral: collateral_change.collateral.id.0,
                        delta: collateral_change.delta.0,
                    },
                });
            }

            for trove_transfer in trove_transfers.into_iter() {
                updates.push(SortableCollateralUpdate {
                    id: trove_transfer.id.0,
                    position_id: trove_transfer.trove.id.0,
                    timestamp: u256_to_naive_date_time(trove_transfer.timestamp.0)
                        .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                    payload: LiquityV2CollateralUpdatePayload::TroveTransfer {
                        to: trove_transfer.to.0,
                    },
                });
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|update| LiquityV2CollateralUpdate {
                timestamp: update.timestamp,
                position_id: update.position_id,
                payload: update.payload,
            })
            .collect())
    }

    pub async fn fetch_stability_pool_positions_at_block(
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
                    .query(StabilityPoolPositionsQuery::build(
                        StabilityPoolPositionsVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.into()),
                            tvl_gt: Some(U256::ZERO.into()),
                        },
                    ))
                    .await
                    .map_err(FetchLiquityV2PositionsAtBlockError::Query)?
                    .stability_pool_positions
            } else {
                self.0
                    .query(StabilityPoolPositionsByCollateralQuery::build(
                        StabilityPoolPositionsByCollateralVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.into()),
                            tvl_gt: Some(U256::ZERO.into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchLiquityV2PositionsAtBlockError::Query)?
                    .stability_pool_positions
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
                    debt: subgraph_position.tvl.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    pub async fn fetch_stability_pool_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        collaterals: Vec<Address>,
    ) -> Result<Vec<LiquityV2StabilityPoolUpdate>, FetchUpdatesInRangeError> {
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
            let stability_pool_debt_changes = if collateral_in.is_empty() {
                self.0
                    .query(StabilityPoolDebtUpdatesInRangeQuery::build(
                        StabilityPoolDebtUpdatesInRangeVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.clone().into()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?
                    .stability_pool_debt_changes
            } else {
                self.0
                    .query(StabilityPoolDebtUpdatesInRangeByCollateralQuery::build(
                        StabilityPoolDebtUpdatesInRangeByCollateralVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            last_id: Some(last_id.clone().into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchUpdatesInRangeError::Query)?
                    .stability_pool_debt_changes
            };

            last_id = if stability_pool_debt_changes.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                stability_pool_debt_changes.last().unwrap().id.0.clone()
            };

            for stability_pool_debt_change in stability_pool_debt_changes.into_iter() {
                updates.push(SortableStabilityPoolUpdate {
                    id: stability_pool_debt_change.id.0,
                    timestamp: u256_to_naive_date_time(stability_pool_debt_change.timestamp.0)
                        .map_err(FetchUpdatesInRangeError::ConvertTimestamp)?,
                    position_id: stability_pool_debt_change.position.id.0,
                    owner: stability_pool_debt_change.position.owner.0,
                    delta: stability_pool_debt_change.delta.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|update| LiquityV2StabilityPoolUpdate {
                timestamp: update.timestamp,
                position_id: update.position_id,
                owner: update.owner,
                delta: update.delta,
            })
            .collect())
    }
}
