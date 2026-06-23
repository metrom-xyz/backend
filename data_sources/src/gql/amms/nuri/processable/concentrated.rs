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
        positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
        serde::SerdeU256,
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use crate::{
    gql::{
        PAGE_SIZE,
        amms::nuri::{
            NuriSubgraphClient,
            processable::commons::{
                ConcentratedPoolEventsInRangeQuery, ConcentratedPoolEventsInRangeVariables,
                ConcentratedPoolInformation, ConcentratedPoolInformationAtBlockQuery,
                InitialConcentratedPositionsQuery, InitialConcentratedPositionsVariables,
                PoolInformationAtBlockVariables,
            },
        },
    },
    traits::{
        DataSource, Update, amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        }
    },
    utils::sort_updates_by_id_asc,
};

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for NuriSubgraphClient {
    fn supports_jit_indexing(&self) -> bool {
        false
    }

    async fn register_jit_indexing_task(
        &self,
        _pool_id: AmmPoolId,
        _campaign_id: alloy::primitives::B256,
        _from_time: NaiveDateTime,
        _to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        anyhow::bail!("This data source does not support JIT indexing")
    }

    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let ConcentratedPoolInformation {
            tick,
            sqrt_price_x96: sqrt_price_x64,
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
            sqrt_price_x96: sqrt_price_x64.0, // will be scaled later
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .client
                .query(InitialConcentratedPositionsQuery::build(
                    InitialConcentratedPositionsVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .await?
                .concentrated_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(ConcentratedAmmPoolLiquidityPosition {
                    id: initial_position.id.0,
                    owner: initial_position.owner.0,
                    liquidity: initial_position.liquidity.0,
                    lower_tick: initial_position.lower_tick,
                    upper_tick: initial_position.upper_tick,
                    tokenized_vault_id: None,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        true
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

        let page_size = PAGE_SIZE / 3;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();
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
                        last_swap_change_id: Some(last_swap_change_id.clone().into()),
                    },
                ))
                .await?;

            if let Some(last) = response.concentrated_liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.concentrated_liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.swap_changes.last() {
                last_swap_change_id = last.id.0.clone();
            }

            let should_break = response.concentrated_liquidity_changes.len() < page_size
                && response.concentrated_liquidity_transfers.len() < page_size
                && response.swap_changes.len() < page_size;

            for liquidity_change in response.concentrated_liquidity_changes.into_iter() {
                updates.push(Update {
                    id: liquidity_change.id.0,
                    timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: liquidity_change.position.id.0,
                        owner: liquidity_change.position.owner.0,
                        lower_tick: liquidity_change.position.lower_tick,
                        upper_tick: liquidity_change.position.upper_tick,
                        delta: liquidity_change.delta.0,
                        tokenized_vault_id: None,
                    },
                });
            }

            for liquidity_transfer in response.concentrated_liquidity_transfers.into_iter() {
                updates.push(Update {
                    id: liquidity_transfer.id.0,
                    timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityTransfer {
                        position_id: liquidity_transfer.position.id.0,
                        to: liquidity_transfer.to.0,
                    },
                });
            }

            for swap_change in response.swap_changes.into_iter() {
                updates.push(Update {
                    id: swap_change.id.0,
                    timestamp: u256_to_naive_date_time(swap_change.timestamp.0)?,
                    event: ConcentratedAmmPoolUpdateEvent::SwapChange {
                        tick: swap_change.tick,
                        sqrt_price_x96: swap_change.sqrt_price_x96.0,
                    },
                });
            }

            if should_break {
                break;
            }
        }

        Ok(sort_updates_by_id_asc(updates)?)
    }

    async fn pool_ready(
        &self,
        _pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool> {
        self.ready(timestamp).await
    }
}
