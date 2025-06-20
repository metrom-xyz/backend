use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use cynic::QueryBuilder;
use tracing::Instrument;

use crate::{
    subgraphs::{
        amms::{velodrome::VelodromeSubgraphClient, FullRangeLiquidityProcessingAmmSubgraphClient},
        SerdeU256, SortableUpdate,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use super::commons::{
    FullRangePoolEventsInRangeQuery, FullRangePoolEventsInRangeVariables,
    InitialFullRangePositionsQuery, InitialFullRangePositionsVariables,
};

#[async_trait::async_trait]
impl FullRangeLiquidityProcessingAmmSubgraphClient for VelodromeSubgraphClient {
    async fn fetch_initial_campaign_positions(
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
                        page_size: self.page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await?
                .full_range_positions;

            last_id = if initial_positions.len() < self.page_size {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(BaseWeightedPosition {
                    id: initial_position.owner.0 .0.into(),
                    owner: initial_position.owner.0,
                    weight: initial_position.liquidity.0,
                    tokenized_vault_id: None,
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
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = self.page_size / 3;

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
                        page_size: self.page_size as i32,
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
                updates.push(SortableUpdate {
                    id: liquidity_change.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: FullRangeAmmPoolUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.position.owner.0 .0.into(),
                            owner: liquidity_change.position.owner.0,
                            delta: liquidity_change.delta.0,
                            tokenized_vault_id: None,
                        },
                    },
                });
            }

            for liquidity_transfer in response.full_range_liquidity_transfers.into_iter() {
                updates.push(SortableUpdate {
                    id: liquidity_transfer.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                        event: FullRangeAmmPoolUpdateEvent::LiquidityTransfer {
                            from: liquidity_transfer.from.0,
                            to: liquidity_transfer.to.0,
                            amount: liquidity_transfer.amount.0,
                        },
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
