use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    subgraphs::{
        amms::ConcentratedLiquidityProcessingAmmSubgraphClient, croc_amm_subgraph_schema as schema,
        SerdeAddress, SerdeBytes, SerdeI256, SerdeU256, SortableUpdate,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
        updates::{ConcentratedAmmPoolUpdateEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time, MAX_TICK, MIN_TICK},
};

use super::CrocSubgraphClient;

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Position")]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: Option<i32>,
    upper_tick: Option<i32>,
    concentrated_liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct InitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    concentrated_liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialCampaignPositionsVariables"
)]
struct InitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, concentratedLiquidity_gt: $concentrated_liquidity_gt }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: Option<i32>,
    upper_tick: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    concentrated_delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "TickChange")]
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
    concentrated_delta_not: Option<SerdeU256>,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_tick_change_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolEventsInRangeVariables"
)]
struct PoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            position_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to,
            concentratedDelta_not: $concentrated_delta_not
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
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
impl ConcentratedLiquidityProcessingAmmSubgraphClient for CrocSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .client
                .query(InitialCampaignPositionsQuery::build(
                    InitialCampaignPositionsVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        concentrated_liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
                    },
                ))
                .in_current_span()
                .await?
                .positions;

            last_id = if initial_positions.len() < self.page_size {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(ConcentratedAmmPoolLiquidityPosition {
                    id: initial_position.id.0,
                    owner: initial_position.owner.0,
                    liquidity: initial_position.concentrated_liquidity.0,
                    lower_tick: initial_position.lower_tick.unwrap_or(MIN_TICK),
                    upper_tick: initial_position.upper_tick.unwrap_or(MAX_TICK),
                    alm_strategy_id: None,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = self.page_size / 2;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_change_id = Bytes::new();
        let mut last_tick_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: self.page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    concentrated_delta_not: Some(U256::ZERO.into()),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_tick_change_id: Some(last_tick_change_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.tick_changes.last() {
                last_tick_change_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.tick_changes.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(SortableUpdate {
                    id: liquidity_change.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.position.id.0,
                            owner: liquidity_change.position.owner.0,
                            lower_tick: liquidity_change.position.lower_tick.unwrap_or(MIN_TICK),
                            upper_tick: liquidity_change.position.upper_tick.unwrap_or(MAX_TICK),
                            delta: liquidity_change.concentrated_delta.0,
                            alm_strategy_id: None,
                        },
                    },
                });
            }

            for tick_moving_swap in response.tick_changes.into_iter() {
                updates.push(SortableUpdate {
                    id: tick_moving_swap.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(tick_moving_swap.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::TickChange(
                            tick_moving_swap.new_tick,
                        ),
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
            .map(|sortable| sortable.update)
            .collect())
    }
}
