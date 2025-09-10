use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::QueryBuilder;
use metrom_commons::{
    types::{
        amm_pool_id::AmmPoolId,
        positions::{
            ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
            TokenizedVaultPosition,
        },
        serde::SerdeU256,
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};
use tracing::Instrument;

use crate::{
    subgraphs::{
        PAGE_SIZE,
        amms::velodrome::{
            VelodromeSubgraphClient,
            processable::commons::{
                ConcentratedPoolInformation, ConcentratedPoolInformationAtBlockQuery,
                PoolInformationAtBlockVariables,
            },
        },
    },
    traits::{
        Update,
        alm::TokenizedVaultUpdateEvent,
        amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        },
    },
    utils::SortableUpdate,
};

use super::commons::{
    ConcentratedPoolEventsInRangeQuery, ConcentratedPoolEventsInRangeVariables,
    InitialAlmStrategyPositionsQuery, InitialAlmStrategyPositionsVariables,
    InitialStandaloneConcentratedPositionsQuery, InitialStandaloneConcentratedPositionsVariables,
};

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for VelodromeSubgraphClient {
    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let ConcentratedPoolInformation {
            tick,
            sqrt_price_x96,
            token0,
            token1,
        } = self
            .client
            .query(ConcentratedPoolInformationAtBlockQuery::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?
            .concentrated_pool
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
            sqrt_price_x96: sqrt_price_x96.0,
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let mut last_id = Bytes::new();

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        loop {
            let initial_positions = self
                .client
                .query(InitialStandaloneConcentratedPositionsQuery::build(
                    InitialStandaloneConcentratedPositionsVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await?
                .concentrated_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.insert_base(ConcentratedAmmPoolLiquidityPosition {
                    id: initial_position.id.0,
                    owner: initial_position.owner.0,
                    liquidity: initial_position.liquidity.0,
                    lower_tick: initial_position.lower_tick,
                    upper_tick: initial_position.upper_tick,
                    tokenized_vault_id: initial_position.alm_strategy.map(|strat| strat.id.0),
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        let mut last_id = Bytes::new();

        loop {
            let initial_positions = self
                .client
                .query(InitialAlmStrategyPositionsQuery::build(
                    InitialAlmStrategyPositionsVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await?
                .alm_strategy_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                let tokenized_vault_id = initial_position.strategy.id.0;
                positions.insert_tokenized_vault(TokenizedVaultPosition {
                    owner: initial_position.owner.0,
                    shares: initial_position.liquidity.0,
                    vault_id: tokenized_vault_id.clone(),
                })?;
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = PAGE_SIZE / 5;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();
        let mut last_alm_strategy_liquidity_transfer_id = Bytes::new();
        let mut last_alm_strategy_liquidity_change_id = Bytes::new();
        let mut last_swap_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(ConcentratedPoolEventsInRangeQuery::build(
                    ConcentratedPoolEventsInRangeVariables {
                        from,
                        to,
                        page_size: page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                        last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                        last_alm_strategy_liquidity_transfer_id: Some(
                            last_alm_strategy_liquidity_transfer_id.clone().into(),
                        ),
                        last_alm_strategy_liquidity_change_id: Some(
                            last_alm_strategy_liquidity_change_id.clone().into(),
                        ),
                        last_swap_change_id: Some(last_swap_change_id.clone().into()),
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
            if let Some(last) = response.alm_strategy_liquidity_changes.last() {
                last_alm_strategy_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.alm_strategy_liquidity_transfers.last() {
                last_alm_strategy_liquidity_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.swap_changes.last() {
                last_swap_change_id = last.id.0.clone();
            }

            let should_break = response.concentrated_liquidity_changes.len() < page_size
                && response.concentrated_liquidity_transfers.len() < page_size
                && response.alm_strategy_liquidity_changes.len() < page_size
                && response.alm_strategy_liquidity_transfers.len() < page_size
                && response.swap_changes.len() < page_size;

            for liquidity_change in response.concentrated_liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.position.id.0,
                            owner: liquidity_change.position.owner.0,
                            lower_tick: liquidity_change.position.lower_tick,
                            upper_tick: liquidity_change.position.upper_tick,
                            delta: liquidity_change.delta.0,
                            tokenized_vault_id: liquidity_change
                                .position
                                .alm_strategy
                                .map(|strat| strat.id.0),
                        },
                    },
                )?);
            }

            for liquidity_transfer in response.concentrated_liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_transfer.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::LiquidityTransfer {
                            position_id: liquidity_transfer.position.id.0,
                            to: liquidity_transfer.to.0,
                        },
                    },
                )?);
            }

            for liquidity_change in response.alm_strategy_liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::TokenizedVault(
                            TokenizedVaultUpdateEvent::LiquidityChange {
                                vault_id: liquidity_change.strategy.id.0,
                                owner: liquidity_change.position.owner.0,
                                delta: liquidity_change.delta.0,
                            },
                        ),
                    },
                )?);
            }

            for liquidity_transfer in response.alm_strategy_liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_transfer.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::TokenizedVault(
                            TokenizedVaultUpdateEvent::LiquidityTransfer {
                                vault_id: liquidity_transfer.strategy.id.0,
                                owner: liquidity_transfer.from.0,
                                to: liquidity_transfer.to.0,
                                amount: liquidity_transfer.amount.0,
                            },
                        ),
                    },
                )?);
            }

            for swap_change in response.swap_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    swap_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(swap_change.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::SwapChange {
                            tick: swap_change.tick,
                            sqrt_price_x96: swap_change.sqrt_price_x96.0,
                        },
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
