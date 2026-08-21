use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::QueryBuilder;
use metrom_commons::types::{
    amm_pool_id::AmmPoolId,
    positions::{
        ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
        TokenizedVaultPosition,
    },
};

use crate::{
    gql::{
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
        DataSource, Update,
        amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        },
    },
};

use super::commons::{
    InitialAlmStrategyPositionsQuery, InitialAlmStrategyPositionsVariables,
    InitialStandaloneConcentratedPositionsQuery, InitialStandaloneConcentratedPositionsVariables,
};

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for VelodromeSubgraphClient {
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
                .await?
                .concentrated_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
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
                .await?
                .alm_strategy_positions;

            last_id = if initial_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.insert_tokenized_vault_position(TokenizedVaultPosition {
                    owner: initial_position.owner.0,
                    shares: initial_position.liquidity.0,
                    vault_id: initial_position.strategy.id.0,
                })?;
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        _: AmmPoolId,
        _: NaiveDateTime,
        _: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        anyhow::bail!("Velodrome data source does not support real-time event processing")
    }

    async fn pool_ready(
        &self,
        _pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool> {
        self.ready(timestamp).await
    }
}
