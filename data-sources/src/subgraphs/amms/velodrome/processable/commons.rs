use cynic::{QueryFragment, QueryVariables};
use metrom_commons::types::serde::{SerdeAddress, SerdeBytes, SerdeI256, SerdeU256};

use crate::subgraphs::velodrome_amm_subgraph_schema as schema;

// concentrated

#[derive(QueryFragment, Debug)]
#[cynic(schema = "nuri-amm-subgraph", graphql_type = "Token")]
pub struct Token {
    pub id: SerdeAddress,
    pub decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "nuri-amm-subgraph", graphql_type = "ConcentratedPool")]
pub struct ConcentratedPoolInformation {
    pub tick: i32,
    pub sqrt_price_x96: SerdeU256,
    pub token0: Token,
    pub token1: Token,
}

#[derive(QueryVariables, Debug)]
pub struct PoolInformationAtBlockVariables {
    pub pool: cynic::Id,
    pub block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "nuri-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
pub struct ConcentratedPoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pub concentrated_pool: Option<ConcentratedPoolInformation>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "AlmStrategy")]
pub struct WrappedAlmStrategyId {
    pub id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "AlmStrategyPosition"
)]
pub struct WrappedAlmStrategyPositionOwner {
    pub owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "ConcentratedPosition"
)]
pub struct InitialStandaloneConcentratedPosition {
    pub id: SerdeBytes,
    pub owner: SerdeAddress,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: SerdeU256,
    pub alm_strategy: Option<WrappedAlmStrategyId>,
}

#[derive(QueryVariables, Debug)]
pub struct InitialStandaloneConcentratedPositionsVariables {
    pub block: i32,
    pub page_size: i32,
    pub pool: String,
    pub liquidity_gt: Option<SerdeU256>,
    pub last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialStandaloneConcentratedPositionsVariables"
)]
pub struct InitialStandaloneConcentratedPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    pub concentrated_positions: Vec<InitialStandaloneConcentratedPosition>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "AlmStrategyPosition"
)]
pub struct InitialAlmStrategyPosition {
    pub id: SerdeBytes,
    pub owner: SerdeAddress,
    pub liquidity: SerdeU256,
    pub strategy: WrappedAlmStrategyId,
}

#[derive(QueryVariables, Debug)]
pub struct InitialAlmStrategyPositionsVariables {
    pub block: i32,
    pub page_size: i32,
    pub pool: String,
    pub liquidity_gt: Option<SerdeU256>,
    pub last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialAlmStrategyPositionsVariables"
)]
pub struct InitialAlmStrategyPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    pub alm_strategy_positions: Vec<InitialAlmStrategyPosition>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "ConcentratedPosition"
)]
pub struct ConcentratedLiquidityChangeEventPosition {
    pub id: SerdeBytes,
    pub owner: SerdeAddress,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub alm_strategy: Option<WrappedAlmStrategyId>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "ConcentratedLiquidityChange"
)]
pub struct ConcentratedLiquidityChange {
    pub id: SerdeBytes,
    pub timestamp: SerdeU256,
    pub delta: SerdeI256,
    pub position: ConcentratedLiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "AlmStrategyLiquidityChange"
)]
pub struct AlmStrategyLiquidityChange {
    pub id: SerdeBytes,
    pub timestamp: SerdeU256,
    pub delta: SerdeI256,
    pub strategy: WrappedAlmStrategyId,
    pub position: WrappedAlmStrategyPositionOwner,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "ConcentratedPosition"
)]
pub struct ConcentratedLiquidityTransferEventPosition {
    pub id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "ConcentratedLiquidityTransfer"
)]
pub struct ConcentratedLiquidityTransfer {
    pub id: SerdeBytes,
    pub timestamp: SerdeU256,
    pub position: ConcentratedLiquidityTransferEventPosition,
    pub to: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "AlmStrategyLiquidityTransfer"
)]
pub struct AlmStrategyLiquidityTransfer {
    pub id: SerdeBytes,
    pub timestamp: SerdeU256,
    pub strategy: WrappedAlmStrategyId,
    pub from: SerdeAddress,
    pub to: SerdeAddress,
    pub amount: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "SwapChange")]
pub struct SwapChange {
    pub id: SerdeBytes,
    pub timestamp: SerdeU256,
    pub tick: i32,
    pub sqrt_price_x96: SerdeU256,
}

#[derive(QueryVariables, Debug)]
pub struct ConcentratedPoolEventsInRangeVariables {
    pub from: Option<SerdeU256>,
    pub to: Option<SerdeU256>,
    pub page_size: i32,
    pub pool: String,
    pub last_liquidity_change_id: Option<SerdeBytes>,
    pub last_liquidity_transfer_id: Option<SerdeBytes>,
    pub last_alm_strategy_liquidity_change_id: Option<SerdeBytes>,
    pub last_alm_strategy_liquidity_transfer_id: Option<SerdeBytes>,
    pub last_swap_change_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "ConcentratedPoolEventsInRangeVariables"
)]
pub struct ConcentratedPoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    pub concentrated_liquidity_changes: Vec<ConcentratedLiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_transfer_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    pub concentrated_liquidity_transfers: Vec<ConcentratedLiquidityTransfer>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_alm_strategy_liquidity_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    pub alm_strategy_liquidity_changes: Vec<AlmStrategyLiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_alm_strategy_liquidity_transfer_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    pub alm_strategy_liquidity_transfers: Vec<AlmStrategyLiquidityTransfer>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_swap_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    pub swap_changes: Vec<SwapChange>,
}

// full range

#[derive(QueryFragment, Debug)]
#[cynic(schema = "nuri-amm-subgraph", graphql_type = "FullRangePool")]
pub struct FullRangePoolInformation {
    pub token0: Token,
    pub token1: Token,
    pub token0_tvl: SerdeU256,
    pub token1_tvl: SerdeU256,
    pub liquidity: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "nuri-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
pub struct FullRangePoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pub full_range_pool: Option<FullRangePoolInformation>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "FullRangePosition")]
pub struct InitialFullRangePosition {
    pub id: SerdeBytes,
    pub owner: SerdeAddress,
    pub liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
pub struct InitialFullRangePositionsVariables {
    pub block: i32,
    pub page_size: i32,
    pub pool: String,
    pub liquidity_gt: Option<SerdeU256>,
    pub last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialFullRangePositionsVariables"
)]
pub struct InitialFullRangePositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    pub full_range_positions: Vec<InitialFullRangePosition>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "FullRangePosition")]
pub struct FullRangeLiquidityChangeEventPosition {
    pub id: SerdeBytes,
    pub owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "FullRangeLiquidityChange"
)]
pub struct FullRangeLiquidityChange {
    pub id: SerdeBytes,
    pub timestamp: SerdeU256,
    pub delta: SerdeI256,
    pub position: FullRangeLiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "FullRangeLiquidityTransfer"
)]
pub struct FullRangeLiquidityTransfer {
    pub id: SerdeBytes,
    pub timestamp: SerdeU256,
    pub from: SerdeAddress,
    pub to: SerdeAddress,
    pub amount: SerdeU256,
}

#[derive(QueryVariables, Debug)]
pub struct FullRangePoolEventsInRangeVariables {
    pub from: Option<SerdeU256>,
    pub to: Option<SerdeU256>,
    pub page_size: i32,
    pub pool: String,
    pub last_liquidity_change_id: Option<SerdeBytes>,
    pub last_liquidity_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "FullRangePoolEventsInRangeVariables"
)]
pub struct FullRangePoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    pub full_range_liquidity_changes: Vec<FullRangeLiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_transfer_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    pub full_range_liquidity_transfers: Vec<FullRangeLiquidityTransfer>,
}

// mixed queries

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "nuri-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
pub struct MixedPoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pub concentrated_pool: Option<ConcentratedPoolInformation>,
    #[arguments(id: $pool, block: { number: $block })]
    pub full_range_pool: Option<FullRangePoolInformation>,
}

#[derive(QueryVariables, Debug)]
pub struct InitialMixedPositionsVariables {
    pub block: i32,
    pub page_size: i32,
    pub pool: String,
    pub liquidity_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialMixedPositionsVariables"
)]
pub struct InitialMixedPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, liquidity_gt: $liquidity_gt }
    )]
    pub concentrated_positions: Vec<InitialStandaloneConcentratedPosition>,
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, liquidity_gt: $liquidity_gt }
    )]
    pub full_range_positions: Vec<InitialFullRangePosition>,
}

#[derive(QueryVariables, Debug)]
pub struct MixedPoolEventsInRangeVariables {
    pub from: Option<SerdeU256>,
    pub to: Option<SerdeU256>,
    pub page_size: i32,
    pub pool: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "MixedPoolEventsInRangeVariables"
)]
pub struct MixedPoolEventsInRangeQuery {
    // concentrated
    #[arguments(
        first: $page_size,
        where: { pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    pub concentrated_liquidity_changes: Vec<ConcentratedLiquidityChange>,
    #[arguments(
        first: $page_size,
        where: { pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    pub concentrated_liquidity_transfers: Vec<ConcentratedLiquidityTransfer>,
    #[arguments(
        first: $page_size,
        where: { pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    pub alm_strategy_liquidity_changes: Vec<AlmStrategyLiquidityChange>,
    #[arguments(
        first: $page_size,
        where: { pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    pub alm_strategy_liquidity_transfers: Vec<AlmStrategyLiquidityTransfer>,
    #[arguments(
        first: $page_size,
        where: { pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    pub swap_changes: Vec<SwapChange>,

    // full range
    #[arguments(
        first: $page_size,
        where: { pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    pub full_range_liquidity_changes: Vec<FullRangeLiquidityChange>,
    #[arguments(
        first: $page_size,
        where: { pool: $pool, timestamp_gt: $from, timestamp_lte: $to }
    )]
    pub full_range_liquidity_transfers: Vec<FullRangeLiquidityTransfer>,
}
