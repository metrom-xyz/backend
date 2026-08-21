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
    },
    utils::humanize_u256,
};

use crate::{
    gql::{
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
};

use super::commons::{InitialFullRangePositionsQuery, InitialFullRangePositionsVariables};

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

    fn supports_fetch_full_range_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_full_range_updates_in_range(
        &self,
        _: AmmPoolId,
        _: NaiveDateTime,
        _: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<BaseUpdateEvent>>> {
        anyhow::bail!("Velodrome data source does not support real-time event processing")
    }
}
