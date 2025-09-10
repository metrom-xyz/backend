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
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        serde::SerdeU256,
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};
use tracing::Instrument;

use crate::{
    humanize_u256,
    subgraphs::{
        PAGE_SIZE,
        amms::velodrome::{
            VelodromeSubgraphClient,
            processable::commons::{
                FullRangePoolInformation, FullRangePoolInformationAtBlockQuery,
                PoolInformationAtBlockVariables,
            },
        },
    },
    traits::{
        BaseUpdateEvent, Update,
        amm::full_range_liquidity::{
            FullRangeLiquidityAmmPool, FullRangeLiquidityProcessableAmmDataSource,
            TokenAddressWithTvl,
        },
    },
    utils::SortableUpdate,
};

use super::commons::{
    FullRangePoolEventsInRangeQuery, FullRangePoolEventsInRangeVariables,
    InitialFullRangePositionsQuery, InitialFullRangePositionsVariables,
};

#[async_trait::async_trait]
impl FullRangeLiquidityProcessableAmmDataSource for VelodromeSubgraphClient {
    async fn fetch_full_range_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let FullRangePoolInformation {
            token0,
            token1,
            token0_tvl,
            token1_tvl,
            liquidity,
        } = self
            .client
            .query(FullRangePoolInformationAtBlockQuery::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?
            .full_range_pool
            .with_context(|| format!("No pool with id {pool_id} at block number {block_number}"))?;

        let token0 = TokenAddressWithTvl {
            address: token0.id.0,
            tvl: humanize_u256(token0_tvl.0, token0.decimals as u8)?,
        };
        let token1 = TokenAddressWithTvl {
            address: token1.id.0,
            tvl: humanize_u256(token1_tvl.0, token1.decimals as u8)?,
        };

        Ok(FullRangeLiquidityAmmPool {
            tokens: vec![token0, token1],
            liquidity: liquidity.0,
        })
    }

    async fn fetch_full_range_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .client
                .query(InitialFullRangePositionsQuery::build(
                    InitialFullRangePositionsVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await?
                .full_range_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(BaseWeightedPosition::new_non_negative(
                    initial_position.owner.0.into(),
                    initial_position.owner.0,
                    initial_position.liquidity.0,
                    None,
                ));
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    async fn fetch_full_range_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<BaseUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = PAGE_SIZE / 2;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(FullRangePoolEventsInRangeQuery::build(
                    FullRangePoolEventsInRangeVariables {
                        from,
                        to,
                        page_size: page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                        last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                    },
                ))
                .in_current_span()
                .await?;

            if let Some(last) = response.full_range_liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.full_range_liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }

            let should_break = response.full_range_liquidity_changes.len() < page_size
                && response.full_range_liquidity_transfers.len() < page_size;

            for liquidity_change in response.full_range_liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: BaseUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.position.owner.0.into(),
                            owner: liquidity_change.position.owner.0,
                            delta: liquidity_change.delta.0,
                            tokenized_vault_id: None,
                        },
                    },
                )?);
            }

            for liquidity_transfer in response.full_range_liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_transfer.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                        event: BaseUpdateEvent::LiquidityTransfer {
                            from: liquidity_transfer.from.0,
                            to: liquidity_transfer.to.0,
                            amount: liquidity_transfer.amount.0,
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
