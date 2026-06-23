use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::types::{
    amm_pool_id::AmmPoolId,
    positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
    serde::{SerdeAddress, SerdeI256, SerdeU256},
};

use crate::{
    gql::{
        PAGE_SIZE, algebra_integral_amm_official_subgraph_schema as schema,
        utils::{cynic_id_to_address, cynic_id_to_bytes, serde_i256_to_i32, serde_u256_to_i32},
    },
    traits::{
        DataSource, Update, amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        }
    },
};

use super::AlgebraIntegralOfficialSubgraphClient;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Token"
)]
struct Token {
    id: cynic::Id,
    decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Pool"
)]
struct PoolInformation {
    tick: SerdeI256,
    sqrt_price: SerdeU256,
    token0: Token,
    token1: Token,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolInformation>,
}

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Tick"
)]
pub struct WrappedTickIdx {
    pub tick_idx: SerdeI256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Position"
)]
struct PositionAtBlock {
    id: cynic::Id,
    owner: SerdeAddress,
    tick_lower: WrappedTickIdx,
    tick_upper: WrappedTickIdx,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    pool: String,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<cynic::Id>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "algebra-integral-amm-official-subgraph",
    graphql_type = "Query",
    variables = "PositionsAtBlockVariables"
)]
struct PositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    positions: Vec<PositionAtBlock>,
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for AlgebraIntegralOfficialSubgraphClient {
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

        let PoolInformation {
            tick,
            sqrt_price,
            token0,
            token1,
        } = self
            .client
            .query(PoolInformationAtBlockQuery::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .await?
            .pool
            .with_context(|| {
                format!(
                    "No pool with id {pool_id} on Algebra Integral at block number {block_number}"
                )
            })?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: cynic_id_to_address(token0.id)?,
                decimals: serde_u256_to_i32(token0.decimals)?,
            },
            token1: TokenAddressWithDecimals {
                address: cynic_id_to_address(token1.id)?,
                decimals: serde_u256_to_i32(token1.decimals)?,
            },
            tick: serde_i256_to_i32(tick)?,
            sqrt_price_x96: sqrt_price.0,
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let mut last_id: cynic::Id = "".into();
        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        loop {
            let subgraph_positions = self
                .client
                .query(PositionsAtBlockQuery::build(PositionsAtBlockVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.clone()),
                    liquidity_gt: Some(U256::ZERO.into()),
                }))
                .await?
                .positions;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_positions.last().unwrap().id.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                let id: Bytes = cynic_id_to_bytes(subgraph_position.id)?;

                positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                    id,
                    owner: subgraph_position.owner.0,
                    liquidity: subgraph_position.liquidity.0,
                    lower_tick: serde_i256_to_i32(subgraph_position.tick_lower.tick_idx)?,
                    upper_tick: serde_i256_to_i32(subgraph_position.tick_upper.tick_idx)?,
                    tokenized_vault_id: None,
                });
            }

            if last_id.inner().is_empty() {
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
        anyhow::bail!("Realtime events processing is not supported by data source");
    }

    async fn pool_ready(
        &self,
        _pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool> {
        self.ready(timestamp).await
    }
}
