use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        amm_pool_id::AmmPoolId,
        positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
        serde::{SerdeAddress, SerdeBytes, SerdeU256},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};
use tracing::Instrument;

use crate::{
    subgraphs::{PAGE_SIZE, carbon_amm_subgraph_schema as schema},
    traits::{
        Update,
        amm::{
            carbon_liquidity::{
                CarbonAmmPoolLiquidityPositionOrder, CarbonAmmPoolUpdateEvent,
                CarbonLiquidityProcessableAmmDataSource,
            },
            concentrated_liquidity::{ConcentratedLiquidityAmmPool, TokenAddressWithDecimals},
        },
    },
    utils::{SortableUpdate, encode_carbon_order_id},
};

use super::CarbonSubgraphClient;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tick: i32,
    token0: Token,
    token1: Token,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolInformation>,
}

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Order")]
struct SubgraphOrder {
    lower_tick: i32,
    upper_tick: i32,
    liquidity: SerdeU256,
    active: bool,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Strategy")]
struct SubgraphStrategy {
    id: SerdeBytes,
    owner: SerdeAddress,
    order0: SubgraphOrder,
    order1: SubgraphOrder,
}

#[derive(QueryVariables, Debug)]
struct InitialStrategiesVariables {
    block: i32,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialStrategiesVariables"
)]
struct InitialStrategiesQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, active: true }
    )]
    strategies: Vec<SubgraphStrategy>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "StrategyChange")]
struct StrategyChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    strategy_id: SerdeBytes,
    owner: SerdeAddress,
    order0: SubgraphOrder,
    order1: SubgraphOrder,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "StrategyTransfer")]
struct StrategyTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    strategy_id: SerdeBytes,
    to: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "StrategyDelete")]
struct StrategyDelete {
    id: SerdeBytes,
    timestamp: SerdeU256,
    strategy_id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "TickChange")]
struct TickChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    new_tick: i32,
}

#[derive(QueryVariables, Debug)]
struct PoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_strategy_change_id: Option<SerdeBytes>,
    last_strategy_transfer_id: Option<SerdeBytes>,
    last_strategy_delete_id: Option<SerdeBytes>,
    last_tick_change_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolEventsInRangeVariables"
)]
struct PoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_strategy_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    strategy_changes: Vec<StrategyChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_strategy_transfer_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    strategy_transfers: Vec<StrategyTransfer>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_strategy_delete_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    strategy_deletes: Vec<StrategyDelete>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tick_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    tick_changes: Vec<TickChange>,
}

#[async_trait::async_trait]
impl CarbonLiquidityProcessableAmmDataSource for CarbonSubgraphClient {
    async fn fetch_carbon_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let PoolInformation {
            tick,
            token0,
            token1,
        } = self
            .client
            .query(PoolInformationAtBlockQuery::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?
            .pool
            .with_context(|| {
                format!("No pool with id {pool_id} on Croc at block number {block_number}")
            })?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: token0.id.0,
                decimals: token0.decimals,
            },
            token1: TokenAddressWithDecimals {
                address: token1.id.0,
                decimals: token1.decimals,
            },
            tick,
            // FIXME: actually fetch this, or implement it in the subgraph
            sqrt_price_x96: U256::ZERO,
        })
    }

    async fn fetch_carbon_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let strategies = self
                .client
                .query(InitialStrategiesQuery::build(InitialStrategiesVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.into()),
                }))
                .in_current_span()
                .await?
                .strategies;

            last_id = if strategies.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                strategies.last().unwrap().id.0.clone()
            };

            for strategy in strategies.into_iter() {
                if strategy.order0.active {
                    positions.push(ConcentratedAmmPoolLiquidityPosition {
                        id: encode_carbon_order_id(strategy.id.0.clone(), 0),
                        owner: strategy.owner.0,
                        lower_tick: strategy.order0.lower_tick,
                        upper_tick: strategy.order0.upper_tick,
                        liquidity: strategy.order0.liquidity.0,
                        tokenized_vault_id: None,
                    });
                }

                if strategy.order1.active {
                    positions.push(ConcentratedAmmPoolLiquidityPosition {
                        id: encode_carbon_order_id(strategy.id.0, 1),
                        owner: strategy.owner.0,
                        lower_tick: strategy.order1.lower_tick,
                        upper_tick: strategy.order1.upper_tick,
                        liquidity: strategy.order1.liquidity.0,
                        tokenized_vault_id: None,
                    });
                }
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    async fn fetch_carbon_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<CarbonAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = PAGE_SIZE / 4;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_strategy_transfer_id = Bytes::new();
        let mut last_strategy_change_id = Bytes::new();
        let mut last_strategy_delete_id = Bytes::new();
        let mut last_tick_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_strategy_change_id: Some(last_strategy_change_id.clone().into()),
                    last_strategy_transfer_id: Some(last_strategy_transfer_id.clone().into()),
                    last_strategy_delete_id: Some(last_strategy_delete_id.clone().into()),
                    last_tick_change_id: Some(last_tick_change_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.strategy_changes.last() {
                last_strategy_change_id = last.id.0.clone();
            }
            if let Some(last) = response.strategy_transfers.last() {
                last_strategy_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.strategy_deletes.last() {
                last_strategy_delete_id = last.id.0.clone();
            }
            if let Some(last) = response.tick_changes.last() {
                last_tick_change_id = last.id.0.clone();
            }

            let should_break = response.strategy_changes.len() < page_size
                && response.strategy_transfers.len() < page_size
                && response.strategy_deletes.len() < page_size
                && response.tick_changes.len() < page_size;

            for strategy_change in response.strategy_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    strategy_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(strategy_change.timestamp.0)?,
                        event: CarbonAmmPoolUpdateEvent::StrategyChange {
                            id: strategy_change.strategy_id.0,
                            owner: strategy_change.owner.0,
                            order0: CarbonAmmPoolLiquidityPositionOrder {
                                lower_tick: strategy_change.order0.lower_tick,
                                upper_tick: strategy_change.order0.upper_tick,
                                liquidity: strategy_change.order0.liquidity.0,
                                active: strategy_change.order0.active,
                            },
                            order1: CarbonAmmPoolLiquidityPositionOrder {
                                lower_tick: strategy_change.order1.lower_tick,
                                upper_tick: strategy_change.order1.upper_tick,
                                liquidity: strategy_change.order1.liquidity.0,
                                active: strategy_change.order1.active,
                            },
                        },
                    },
                )?);
            }

            for strategy_transfer in response.strategy_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    strategy_transfer.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(strategy_transfer.timestamp.0)?,
                        event: CarbonAmmPoolUpdateEvent::StrategyTransfer {
                            id: strategy_transfer.strategy_id.0,
                            to: strategy_transfer.to.0,
                        },
                    },
                )?);
            }

            for strategy_delete in response.strategy_deletes.into_iter() {
                updates.push(SortableUpdate::new(
                    strategy_delete.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(strategy_delete.timestamp.0)?,
                        event: CarbonAmmPoolUpdateEvent::StrategyDelete(
                            strategy_delete.strategy_id.0,
                        ),
                    },
                )?);
            }

            for tick_change in response.tick_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    tick_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(tick_change.timestamp.0)?,
                        event: CarbonAmmPoolUpdateEvent::TickChange(tick_change.new_tick),
                    },
                )?);
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }
}
