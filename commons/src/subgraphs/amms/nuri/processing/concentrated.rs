use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use cynic::QueryBuilder;
use tracing::Instrument;

use crate::{
    subgraphs::{
        amms::{nuri::NuriSubgraphClient, ConcentratedLiquidityProcessingAmmSubgraphClient},
        SerdeU256, SortableUpdate,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::ConcentratedAmmPoolLiquidityPosition,
        updates::{ConcentratedAmmPoolUpdateEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use super::commons::{
    ConcentratedPoolEventsInRangeQuery, ConcentratedPoolEventsInRangeVariables,
    InitialConcentratedPositionsQuery, InitialConcentratedPositionsVariables,
};

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessingAmmSubgraphClient for NuriSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<ConcentratedAmmPoolLiquidityPosition>> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .client
                .query(InitialConcentratedPositionsQuery::build(
                    InitialConcentratedPositionsVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await?
                .concentrated_positions;

            last_id = if initial_positions.len() < self.page_size {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(ConcentratedAmmPoolLiquidityPosition {
                    id: initial_position.id.0,
                    owner: initial_position.owner.0,
                    liquidity: initial_position.liquidity.0,
                    direct: false,
                    lower_tick: initial_position.lower_tick,
                    upper_tick: initial_position.upper_tick,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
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

        let page_size = self.page_size / 3;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();
        let mut last_tick_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(ConcentratedPoolEventsInRangeQuery::build(
                    ConcentratedPoolEventsInRangeVariables {
                        from,
                        to,
                        page_size: self.page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                        last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                        last_tick_change_id: Some(last_tick_change_id.clone().into()),
                    },
                ))
                .in_current_span()
                .await?;

            if let Some(last) = response.concentrated_liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.concentrated_liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.tick_moving_swaps.last() {
                last_tick_change_id = last.id.0.clone();
            }

            let should_break = response.concentrated_liquidity_changes.len() < page_size
                && response.concentrated_liquidity_transfers.len() < page_size
                && response.tick_moving_swaps.len() < page_size;

            for liquidity_change in response.concentrated_liquidity_changes.into_iter() {
                if !liquidity_change.position.direct {
                    updates.push(SortableUpdate {
                        id: liquidity_change.id.0,
                        update: Update {
                            timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                            event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                                position_id: liquidity_change.position.id.0,
                                owner: liquidity_change.position.owner.0,
                                lower_tick: liquidity_change.position.lower_tick,
                                upper_tick: liquidity_change.position.upper_tick,
                                direct: false,
                                delta: liquidity_change.delta.0,
                            },
                        },
                    });
                }
            }

            for liquidity_transfer in response.concentrated_liquidity_transfers.into_iter() {
                if !liquidity_transfer.position.direct {
                    updates.push(SortableUpdate {
                        id: liquidity_transfer.id.0,
                        update: Update {
                            timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                            event: ConcentratedAmmPoolUpdateEvent::LiquidityTransfer {
                                position_id: liquidity_transfer.position.id.0,
                                to: liquidity_transfer.to.0,
                            },
                        },
                    });
                }
            }

            for tick_moving_swap in response.tick_moving_swaps.into_iter() {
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
