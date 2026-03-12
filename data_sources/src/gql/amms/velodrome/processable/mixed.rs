use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use cynic::QueryBuilder;
use metrom_commons::{
    types::{
        amm_pool_id::AmmPoolId,
        positions::{
            BaseWeightedPosition, BaseWeightedPositions, ConcentratedAmmPoolLiquidityPosition,
            ConcentratedAmmPoolLiquidityPositions, MixedAmmPoolLiquidityPositions,
            TokenizedVaultPosition,
        },
    },
    utils::humanize_u256,
};

use crate::{
    gql::{
        PAGE_SIZE,
        amms::velodrome::{
            VelodromeSubgraphClient,
            processable::commons::{
                MixedPoolInformationAtBlockQuery, PoolInformationAtBlockVariables,
            },
        },
    },
    traits::amm::{
        concentrated_liquidity::{
            ConcentratedLiquidityAmmPool, ConcentratedLiquidityProcessableAmmDataSource,
            TokenAddressWithDecimals,
        },
        full_range_liquidity::{
            FullRangeLiquidityAmmPool, FullRangeLiquidityProcessableAmmDataSource,
            TokenAddressWithTvl,
        },
        mixed_liquidity::{MixedLiquidityAmmPool, MixedLiquidityProcessableAmmDataSource},
    },
};

use super::commons::{
    InitialAlmStrategyPosition, InitialAlmStrategyPositionsQuery,
    InitialAlmStrategyPositionsVariables, InitialFullRangePosition, InitialFullRangePositionsQuery,
    InitialFullRangePositionsVariables, InitialMixedPositionsQuery, InitialMixedPositionsVariables,
    InitialStandaloneConcentratedPosition, InitialStandaloneConcentratedPositionsQuery,
    InitialStandaloneConcentratedPositionsVariables,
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

impl From<InitialFullRangePosition> for BaseWeightedPosition {
    fn from(value: InitialFullRangePosition) -> Self {
        Self::new_non_negative(value.owner.0.into(), value.owner.0, value.liquidity.0, None)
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
            positions.insert_base_position(initial_position.into());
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
                .await?
                .concentrated_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.insert_base_position(initial_position.into());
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
                .await?
                .alm_strategy_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.insert_tokenized_vault_position(initial_position.into())?;
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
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

    fn as_concentrated_liquidity(&self) -> &dyn ConcentratedLiquidityProcessableAmmDataSource {
        self
    }

    fn as_full_range_liquidity(&self) -> &dyn FullRangeLiquidityProcessableAmmDataSource {
        self
    }
}
