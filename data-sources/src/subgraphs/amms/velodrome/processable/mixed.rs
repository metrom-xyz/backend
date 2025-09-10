use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use chrono::NaiveDateTime;
use cynic::QueryBuilder;
use metrom_commons::{
    types::{
        amm_pool_id::AmmPoolId,
        positions::{
            BaseWeightedPosition, BaseWeightedPositions, ConcentratedAmmPoolLiquidityPosition,
            ConcentratedAmmPoolLiquidityPositions, MixedAmmPoolLiquidityPositions,
            TokenizedVaultPosition,
        },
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
                MixedPoolInformationAtBlockQuery, PoolInformationAtBlockVariables,
            },
        },
    },
    traits::{
        BaseUpdateEvent, Update,
        alm::TokenizedVaultUpdateEvent,
        amm::{
            concentrated_liquidity::{
                ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
                ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
            },
            full_range_liquidity::{
                FullRangeLiquidityAmmPool, FullRangeLiquidityProcessableAmmDataSource,
                TokenAddressWithTvl,
            },
            mixed_liquidity::{
                MixedLiquidityAmmPool, MixedLiquidityAmmPoolUpdateEvents,
                MixedLiquidityProcessableAmmDataSource,
            },
        },
    },
    utils::SortableUpdate,
};

use super::commons::{
    AlmStrategyLiquidityChange, AlmStrategyLiquidityTransfer, ConcentratedLiquidityChange,
    ConcentratedLiquidityTransfer, ConcentratedPoolEventsInRangeQuery,
    ConcentratedPoolEventsInRangeVariables, FullRangeLiquidityChange, FullRangeLiquidityTransfer,
    FullRangePoolEventsInRangeQuery, FullRangePoolEventsInRangeVariables,
    InitialAlmStrategyPosition, InitialAlmStrategyPositionsQuery,
    InitialAlmStrategyPositionsVariables, InitialFullRangePosition, InitialFullRangePositionsQuery,
    InitialFullRangePositionsVariables, InitialMixedPositionsQuery, InitialMixedPositionsVariables,
    InitialStandaloneConcentratedPosition, InitialStandaloneConcentratedPositionsQuery,
    InitialStandaloneConcentratedPositionsVariables, MixedPoolEventsInRangeQuery,
    MixedPoolEventsInRangeVariables, SwapChange,
};

impl From<InitialStandaloneConcentratedPosition> for ConcentratedAmmPoolLiquidityPosition {
    fn from(value: InitialStandaloneConcentratedPosition) -> Self {
        Self {
            id: value.id.0,
            owner: value.owner.0,
            liquidity: value.liquidity.0,
            lower_tick: value.lower_tick,
            upper_tick: value.upper_tick,
            tokenized_vault_id: value.alm_strategy.map(|strat| strat.id.0),
        }
    }
}

impl From<InitialAlmStrategyPosition> for TokenizedVaultPosition {
    fn from(value: InitialAlmStrategyPosition) -> Self {
        Self {
            owner: value.owner.0,
            shares: value.liquidity.0,
            vault_id: value.strategy.id.0,
        }
    }
}

impl TryFrom<ConcentratedLiquidityTransfer> for Update<ConcentratedAmmPoolUpdateEvent> {
    type Error = anyhow::Error;

    fn try_from(value: ConcentratedLiquidityTransfer) -> anyhow::Result<Self> {
        Ok(Self {
            timestamp: u256_to_naive_date_time(value.timestamp.0)?,
            event: ConcentratedAmmPoolUpdateEvent::LiquidityTransfer {
                position_id: value.position.id.0,
                to: value.to.0,
            },
        })
    }
}

impl TryFrom<ConcentratedLiquidityChange> for Update<ConcentratedAmmPoolUpdateEvent> {
    type Error = anyhow::Error;

    fn try_from(value: ConcentratedLiquidityChange) -> anyhow::Result<Self> {
        Ok(Self {
            timestamp: u256_to_naive_date_time(value.timestamp.0)?,
            event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                position_id: value.position.id.0,
                owner: value.position.owner.0,
                lower_tick: value.position.lower_tick,
                upper_tick: value.position.upper_tick,
                delta: value.delta.0,
                tokenized_vault_id: value.position.alm_strategy.map(|strat| strat.id.0),
            },
        })
    }
}

impl TryFrom<AlmStrategyLiquidityTransfer> for Update<ConcentratedAmmPoolUpdateEvent> {
    type Error = anyhow::Error;

    fn try_from(value: AlmStrategyLiquidityTransfer) -> anyhow::Result<Self> {
        Ok(Self {
            timestamp: u256_to_naive_date_time(value.timestamp.0)?,
            event: ConcentratedAmmPoolUpdateEvent::TokenizedVault(
                TokenizedVaultUpdateEvent::LiquidityTransfer {
                    owner: value.from.0,
                    to: value.to.0,
                    amount: value.amount.0,
                    vault_id: value.strategy.id.0,
                },
            ),
        })
    }
}

impl TryFrom<AlmStrategyLiquidityChange> for Update<ConcentratedAmmPoolUpdateEvent> {
    type Error = anyhow::Error;

    fn try_from(value: AlmStrategyLiquidityChange) -> anyhow::Result<Self> {
        Ok(Self {
            timestamp: u256_to_naive_date_time(value.timestamp.0)?,
            event: ConcentratedAmmPoolUpdateEvent::TokenizedVault(
                TokenizedVaultUpdateEvent::LiquidityChange {
                    vault_id: value.strategy.id.0,
                    owner: value.position.owner.0,
                    delta: value.delta.0,
                },
            ),
        })
    }
}

impl TryFrom<SwapChange> for Update<ConcentratedAmmPoolUpdateEvent> {
    type Error = anyhow::Error;

    fn try_from(value: SwapChange) -> anyhow::Result<Self> {
        Ok(Self {
            timestamp: u256_to_naive_date_time(value.timestamp.0)?,
            event: ConcentratedAmmPoolUpdateEvent::SwapChange {
                tick: value.tick,
                sqrt_price_x96: value.sqrt_price_x96.0,
            },
        })
    }
}

impl From<InitialFullRangePosition> for BaseWeightedPosition {
    fn from(value: InitialFullRangePosition) -> Self {
        Self::new_non_negative(value.owner.0.into(), value.owner.0, value.liquidity.0, None)
    }
}

impl TryFrom<FullRangeLiquidityTransfer> for Update<BaseUpdateEvent> {
    type Error = anyhow::Error;

    fn try_from(value: FullRangeLiquidityTransfer) -> anyhow::Result<Self> {
        Ok(Self {
            timestamp: u256_to_naive_date_time(value.timestamp.0)?,
            event: BaseUpdateEvent::LiquidityTransfer {
                from: value.from.0,
                to: value.to.0,
                amount: value.amount.0,
            },
        })
    }
}

impl TryFrom<FullRangeLiquidityChange> for Update<BaseUpdateEvent> {
    type Error = anyhow::Error;

    fn try_from(value: FullRangeLiquidityChange) -> anyhow::Result<Self> {
        Ok(Self {
            timestamp: u256_to_naive_date_time(value.timestamp.0)?,
            event: BaseUpdateEvent::LiquidityChange {
                position_id: value.position.owner.0.into(),
                owner: value.position.owner.0,
                delta: value.delta.0,
                tokenized_vault_id: None,
            },
        })
    }
}

impl VelodromeSubgraphClient {
    async fn fetch_concentrated_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
        first_page: Vec<InitialStandaloneConcentratedPosition>,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        let first_page_len = first_page.len();
        if first_page_len == 0 {
            return Ok(positions);
        }
        let mut last_id = first_page.last().unwrap().id.0.clone();

        for initial_position in first_page.into_iter() {
            positions.insert_base(initial_position.into());
        }

        if first_page_len < PAGE_SIZE {
            return Ok(positions);
        }

        loop {
            let initial_positions = self
                .client
                .query(InitialStandaloneConcentratedPositionsQuery::build(
                    InitialStandaloneConcentratedPositionsVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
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
                positions.insert_base(initial_position.into());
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
                        liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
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
                positions.insert_tokenized_vault(initial_position.into())?;
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetch_concentrated_updates_in_range(
        &self,
        page_size: usize,
        from: Option<SerdeU256>,
        to: Option<SerdeU256>,
        pool_id: AmmPoolId,
        liquidity_transfers_first_page: Vec<ConcentratedLiquidityTransfer>,
        liquidity_changes_first_page: Vec<ConcentratedLiquidityChange>,
        alm_strategy_liquidity_transfers_first_page: Vec<AlmStrategyLiquidityTransfer>,
        alm_strategy_liquidity_changes_first_page: Vec<AlmStrategyLiquidityChange>,
        swap_changes_first_page: Vec<SwapChange>,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        let should_break = liquidity_transfers_first_page.len() < page_size
            && liquidity_changes_first_page.len() < page_size
            && alm_strategy_liquidity_transfers_first_page.len() < page_size
            && alm_strategy_liquidity_changes_first_page.len() < page_size
            && swap_changes_first_page.len() < page_size;

        let mut last_liquidity_transfer_id =
            liquidity_transfers_first_page.last().unwrap().id.0.clone();
        let mut last_liquidity_change_id =
            liquidity_changes_first_page.last().unwrap().id.0.clone();
        let mut last_alm_strategy_liquidity_transfer_id =
            alm_strategy_liquidity_transfers_first_page
                .last()
                .unwrap()
                .id
                .0
                .clone();
        let mut last_alm_strategy_liquidity_change_id = alm_strategy_liquidity_changes_first_page
            .last()
            .unwrap()
            .id
            .0
            .clone();
        let mut last_swap_change_id = swap_changes_first_page.last().unwrap().id.0.clone();

        let mut updates: Vec<SortableUpdate<Update<ConcentratedAmmPoolUpdateEvent>>> = vec![];
        for update in liquidity_transfers_first_page.into_iter() {
            updates.push(SortableUpdate::new(
                update.id.0.clone(),
                update.try_into()?,
            )?);
        }
        for update in liquidity_changes_first_page.into_iter() {
            updates.push(SortableUpdate::new(
                update.id.0.clone(),
                update.try_into()?,
            )?);
        }
        for update in swap_changes_first_page.into_iter() {
            updates.push(SortableUpdate::new(
                update.id.0.clone(),
                update.try_into()?,
            )?);
        }

        if should_break {
            updates.sort_by_key(|update| update.id);
            return Ok(updates
                .into_iter()
                .map(|sortable| sortable.update)
                .collect());
        }

        loop {
            let ConcentratedPoolEventsInRangeQuery {
                concentrated_liquidity_transfers,
                concentrated_liquidity_changes,
                alm_strategy_liquidity_transfers,
                alm_strategy_liquidity_changes,
                swap_changes,
            } = self
                .client
                .query(ConcentratedPoolEventsInRangeQuery::build(
                    ConcentratedPoolEventsInRangeVariables {
                        from,
                        to,
                        page_size: page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_liquidity_transfer_id: Some(last_liquidity_transfer_id.into()),
                        last_liquidity_change_id: Some(last_liquidity_change_id.into()),
                        last_alm_strategy_liquidity_transfer_id: Some(
                            last_alm_strategy_liquidity_transfer_id.into(),
                        ),
                        last_alm_strategy_liquidity_change_id: Some(
                            last_alm_strategy_liquidity_change_id.into(),
                        ),
                        last_swap_change_id: Some(last_swap_change_id.into()),
                    },
                ))
                .in_current_span()
                .await?;

            last_liquidity_transfer_id = if concentrated_liquidity_transfers.len() < page_size {
                Bytes::new()
            } else {
                concentrated_liquidity_transfers
                    .last()
                    .unwrap()
                    .id
                    .0
                    .clone()
            };
            last_liquidity_change_id = if concentrated_liquidity_changes.len() < page_size {
                Bytes::new()
            } else {
                concentrated_liquidity_changes.last().unwrap().id.0.clone()
            };
            last_alm_strategy_liquidity_transfer_id =
                if alm_strategy_liquidity_transfers.len() < page_size {
                    Bytes::new()
                } else {
                    alm_strategy_liquidity_transfers
                        .last()
                        .unwrap()
                        .id
                        .0
                        .clone()
                };
            last_alm_strategy_liquidity_change_id =
                if alm_strategy_liquidity_changes.len() < page_size {
                    Bytes::new()
                } else {
                    alm_strategy_liquidity_changes.last().unwrap().id.0.clone()
                };
            last_swap_change_id = if swap_changes.len() < page_size {
                Bytes::new()
            } else {
                swap_changes.last().unwrap().id.0.clone()
            };

            let should_break = concentrated_liquidity_transfers.len() < page_size
                && concentrated_liquidity_changes.len() < page_size
                && alm_strategy_liquidity_transfers.len() < page_size
                && alm_strategy_liquidity_changes.len() < page_size
                && swap_changes.len() < page_size;

            for update in concentrated_liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    update.id.0.clone(),
                    update.try_into()?,
                )?);
            }
            for update in concentrated_liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    update.id.0.clone(),
                    update.try_into()?,
                )?);
            }
            for update in alm_strategy_liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    update.id.0.clone(),
                    update.try_into()?,
                )?);
            }
            for update in alm_strategy_liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    update.id.0.clone(),
                    update.try_into()?,
                )?);
            }
            for update in swap_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    update.id.0.clone(),
                    update.try_into()?,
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

    async fn fetch_full_range_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
        first_page: Vec<InitialFullRangePosition>,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut positions: Vec<BaseWeightedPosition> =
            first_page.into_iter().map(|pos| pos.into()).collect();

        if positions.len() < PAGE_SIZE {
            return Ok(positions.into());
        }

        let mut last_id: Bytes = positions.last().unwrap().owner.into();

        loop {
            let initial_positions = self
                .client
                .query(InitialFullRangePositionsQuery::build(
                    InitialFullRangePositionsVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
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
                positions.push(initial_position.into());
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    async fn fetch_full_range_updates_in_range(
        &self,
        page_size: usize,
        from: Option<SerdeU256>,
        to: Option<SerdeU256>,
        pool_id: AmmPoolId,
        liquidity_transfers_first_page: Vec<FullRangeLiquidityTransfer>,
        liquidity_changes_first_page: Vec<FullRangeLiquidityChange>,
    ) -> anyhow::Result<Vec<Update<BaseUpdateEvent>>> {
        let should_break = liquidity_transfers_first_page.len() < page_size
            && liquidity_changes_first_page.len() < page_size;

        let mut last_liquidity_transfer_id =
            liquidity_transfers_first_page.last().unwrap().id.0.clone();
        let mut last_liquidity_change_id =
            liquidity_changes_first_page.last().unwrap().id.0.clone();

        let mut updates: Vec<SortableUpdate<Update<BaseUpdateEvent>>> = vec![];
        for update in liquidity_transfers_first_page.into_iter() {
            updates.push(SortableUpdate::new(
                update.id.0.clone(),
                update.try_into()?,
            )?);
        }
        for update in liquidity_changes_first_page.into_iter() {
            updates.push(SortableUpdate::new(
                update.id.0.clone(),
                update.try_into()?,
            )?);
        }

        if should_break {
            updates.sort_by_key(|update| update.id);

            return Ok(updates
                .into_iter()
                .map(|sortable| sortable.update)
                .collect());
        }

        loop {
            let FullRangePoolEventsInRangeQuery {
                full_range_liquidity_transfers,
                full_range_liquidity_changes,
            } = self
                .client
                .query(FullRangePoolEventsInRangeQuery::build(
                    FullRangePoolEventsInRangeVariables {
                        from,
                        to,
                        page_size: page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_liquidity_transfer_id: Some(last_liquidity_transfer_id.into()),
                        last_liquidity_change_id: Some(last_liquidity_change_id.into()),
                    },
                ))
                .in_current_span()
                .await?;

            last_liquidity_transfer_id = if full_range_liquidity_transfers.len() < page_size {
                Bytes::new()
            } else {
                full_range_liquidity_transfers.last().unwrap().id.0.clone()
            };
            last_liquidity_change_id = if full_range_liquidity_changes.len() < page_size {
                Bytes::new()
            } else {
                full_range_liquidity_changes.last().unwrap().id.0.clone()
            };

            let should_break = full_range_liquidity_transfers.len() < page_size
                && full_range_liquidity_changes.len() < page_size;

            for update in full_range_liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    update.id.0.clone(),
                    update.try_into()?,
                )?);
            }
            for update in full_range_liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    update.id.0.clone(),
                    update.try_into()?,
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

#[async_trait::async_trait]
impl MixedLiquidityProcessableAmmDataSource for VelodromeSubgraphClient {
    async fn fetch_mixed_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<MixedLiquidityAmmPool> {
        let response = self
            .client
            .query(MixedPoolInformationAtBlockQuery::build(
                PoolInformationAtBlockVariables {
                    pool: pool_id.encode_hex_with_prefix().into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?;

        if let Some(pool) = response.concentrated_pool {
            Ok(MixedLiquidityAmmPool::Concentrated(
                ConcentratedLiquidityAmmPool {
                    token0: TokenAddressWithDecimals {
                        address: pool.token0.id.0,
                        decimals: pool.token0.decimals,
                    },
                    token1: TokenAddressWithDecimals {
                        address: pool.token1.id.0,
                        decimals: pool.token1.decimals,
                    },
                    tick: pool.tick,
                    sqrt_price_x96: pool.sqrt_price_x96.0, // will be scaled later
                },
            ))
        } else if let Some(pool) = response.full_range_pool {
            let token0 = TokenAddressWithTvl {
                address: pool.token0.id.0,
                tvl: humanize_u256(pool.token0_tvl.0, pool.token0.decimals as u8)?,
            };
            let token1 = TokenAddressWithTvl {
                address: pool.token1.id.0,
                tvl: humanize_u256(pool.token1_tvl.0, pool.token1.decimals as u8)?,
            };

            Ok(MixedLiquidityAmmPool::FullRange(
                FullRangeLiquidityAmmPool {
                    tokens: vec![token0, token1],
                    liquidity: pool.liquidity.0,
                },
            ))
        } else {
            anyhow::bail!("No pool with id {pool_id} was found")
        }
    }

    async fn fetch_mixed_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<MixedAmmPoolLiquidityPositions> {
        // the first page fetched is used to understand how to proceed next,
        // if with the full range or concentrated liquidity approaches
        let response = self
            .client
            .query(InitialMixedPositionsQuery::build(
                InitialMixedPositionsVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    liquidity_gt: Some(U256::ZERO.into()),
                },
            ))
            .in_current_span()
            .await?;

        if !response.concentrated_positions.is_empty() {
            Ok(MixedAmmPoolLiquidityPositions::Concentrated(
                self.fetch_concentrated_initial_campaign_positions(
                    block_number,
                    pool_id,
                    response.concentrated_positions,
                )
                .await?,
            ))
        } else if !response.full_range_positions.is_empty() {
            Ok(MixedAmmPoolLiquidityPositions::FullRange(
                self.fetch_full_range_initial_campaign_positions(
                    block_number,
                    pool_id,
                    response.full_range_positions,
                )
                .await?,
            ))
        } else {
            anyhow::bail!("No pool with id {pool_id} was found")
        }
    }

    async fn fetch_mixed_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<MixedLiquidityAmmPoolUpdateEvents> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = PAGE_SIZE / 3;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let response = self
            .client
            .query(MixedPoolEventsInRangeQuery::build(
                MixedPoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                },
            ))
            .in_current_span()
            .await?;

        if !response.concentrated_liquidity_transfers.is_empty() {
            Ok(MixedLiquidityAmmPoolUpdateEvents::Concentrated(
                self.fetch_concentrated_updates_in_range(
                    page_size,
                    from,
                    to,
                    pool_id,
                    response.concentrated_liquidity_transfers,
                    response.concentrated_liquidity_changes,
                    response.alm_strategy_liquidity_transfers,
                    response.alm_strategy_liquidity_changes,
                    response.swap_changes,
                )
                .await?,
            ))
        } else if !response.full_range_liquidity_transfers.is_empty() {
            Ok(MixedLiquidityAmmPoolUpdateEvents::FullRange(
                self.fetch_full_range_updates_in_range(
                    page_size,
                    from,
                    to,
                    pool_id,
                    response.full_range_liquidity_transfers,
                    response.full_range_liquidity_changes,
                )
                .await?,
            ))
        } else {
            anyhow::bail!("No pool with id {pool_id} was found")
        }
    }

    fn as_concentrated_liquidity(&self) -> &dyn ConcentratedLiquidityProcessableAmmDataSource {
        self
    }

    fn as_full_range_liquidity(&self) -> &dyn FullRangeLiquidityProcessableAmmDataSource {
        self
    }
}
