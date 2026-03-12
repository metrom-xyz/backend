use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        amm_pool_id::AmmPoolId,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        serde::{SerdeAddress, SerdeBytes, SerdeU256},
    },
    utils::humanize_u256,
};

use crate::{
    gql::{PAGE_SIZE, stabull_amm_subgraph_schema as schema},
    traits::{
        BaseUpdateEvent, Update,
        amm::full_range_liquidity::{
            FullRangeLiquidityAmmPool, FullRangeLiquidityProcessableAmmDataSource,
            TokenAddressWithTvl,
        },
    },
};

use super::StabullSubgraphClient;

// pair information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stabull-amm-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stabull-amm-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    token0: Token,
    token1: Token,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "stabull-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolInformation>,
}

// campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stabull-amm-subgraph", graphql_type = "Position")]
struct LiquidityPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    pool: Option<String>,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "stabull-amm-subgraph",
    graphql_type = "Query",
    variables = "PositionsAtBlockVariables"
)]
struct PositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    positions: Vec<LiquidityPosition>,
}

#[async_trait::async_trait]
impl FullRangeLiquidityProcessableAmmDataSource for StabullSubgraphClient {
    async fn fetch_full_range_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool> {
        let PoolInformation {
            token0,
            token1,
            token0_tvl,
            token1_tvl,
            liquidity,
        } = self
            .client
            .query(PoolInformationAtBlockQuery::build(
                PoolInformationAtBlockVariables {
                    pool: pool_id.encode_hex_with_prefix().into(),
                    block: block_number as i32,
                },
            ))
            .await?
            .pool
            .with_context(|| {
                format!("No pool with id {pool_id} on Stabull at block number {block_number}")
            })?;

        Ok(FullRangeLiquidityAmmPool {
            liquidity: liquidity.0,
            tokens: vec![
                TokenAddressWithTvl {
                    address: token0.id.0,
                    tvl: humanize_u256(token0_tvl.0, token0.decimals as u8).with_context(|| {
                        format!(
                            "Could not humanize token 0 tvl {} for Stabull pool with id {}",
                            token0_tvl.0, pool_id
                        )
                    })?,
                },
                TokenAddressWithTvl {
                    address: token1.id.0,
                    tvl: humanize_u256(token1_tvl.0, token0.decimals as u8).with_context(|| {
                        format!(
                            "Could not humanize token 1 tvl {} for Stabull pool with id {}",
                            token1_tvl.0, pool_id
                        )
                    })?,
                },
            ],
        })
    }

    async fn fetch_full_range_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id: Bytes = Bytes::new();

        let mut positions = vec![];
        loop {
            let subgraph_positions = self
                .client
                .query(PositionsAtBlockQuery::build(PositionsAtBlockVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: Some(pool_id.encode_hex_with_prefix()),
                    last_id: Some(last_id.into()),
                    liquidity_gt: Some(U256::ZERO.into()),
                }))
                .await?
                .positions;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions {
                let id = subgraph_position.id.0;

                positions.push(BaseWeightedPosition::new_non_negative(
                    id,
                    subgraph_position.owner.0,
                    subgraph_position.liquidity.0,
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
        anyhow::bail!("Stabull does not support real-time events processing")
    }
}
