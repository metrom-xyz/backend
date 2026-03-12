use std::collections::HashMap;

use alloy::{hex::ToHexExt, primitives::Bytes};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::{
    types::{
        amm_pool_id::AmmPoolId,
        positions::{BaseWeightedPosition, BaseWeightedPositions, TokenizedVaultPosition},
        serde::{SerdeAddress, SerdeF64},
    },
    utils::dehumanize_u256,
};

use crate::{
    gql::{PAGE_SIZE, balancer_v3_pools_amm_subgraph_schema as schema},
    traits::{
        BaseUpdateEvent, Update,
        amm::full_range_liquidity::{
            FullRangeLiquidityAmmPool, FullRangeLiquidityProcessableAmmDataSource,
            TokenAddressWithTvl,
        },
    },
};

use super::BalancerV3SubgraphClient;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "PoolToken")]
struct Token {
    address: SerdeAddress,
    balance: SerdeF64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tokens: Vec<Token>,
    total_shares: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "balancer-v3-pools-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolInformation>,
}

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "User")]
struct WrappedUser {
    id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "PoolShare")]
struct PoolShareAtBlock {
    id: cynic::Id,
    user: WrappedUser,
    balance: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct PoolSharesAtBlockVariables {
    block: i32,
    page_size: i32,
    pool: String,
    balance_gt: Option<SerdeF64>,
    last_id: Option<cynic::Id>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "balancer-v3-pools-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolSharesAtBlockVariables"
)]
struct PoolSharesAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, balance_gt: $balance_gt }
    )]
    pool_shares: Vec<PoolShareAtBlock>,
}

#[async_trait::async_trait]
impl FullRangeLiquidityProcessableAmmDataSource for BalancerV3SubgraphClient {
    async fn fetch_full_range_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let PoolInformation {
            tokens,
            total_shares,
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
                format!("No pool with id {pool_id} on Uniswap v3 at block number {block_number}")
            })?;

        Ok(FullRangeLiquidityAmmPool {
            liquidity: dehumanize_u256(total_shares.0, 18).with_context(|| {
                format!(
                    "Could not scale total shares {} with 18 decimals",
                    total_shares.0
                )
            })?,
            tokens: tokens
                .into_iter()
                .map(|token| TokenAddressWithTvl {
                    address: token.address.0,
                    tvl: token.balance.0,
                })
                .collect(),
        })
    }

    async fn fetch_full_range_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id: cynic::Id = "".into();

        let mut tokenized_vault_positions: HashMap<Bytes, Vec<TokenizedVaultPosition>> =
            HashMap::new();

        let mut futures = self
            .tokenized_vaults
            .iter()
            .map(|tokenized_vault| tokenized_vault.fetch_positions_at_block(block_number, pool_id))
            .collect::<FuturesUnordered<_>>();

        while let Some(result) = futures.next().await {
            tokenized_vault_positions.extend(
                result
                    .context("Could not fetch tokenized vault positions")?
                    .into_iter(),
            );
        }

        let mut positions = vec![];

        loop {
            let subgraph_positions = self
                .client
                .query(PoolSharesAtBlockQuery::build(PoolSharesAtBlockVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.clone()),
                    balance_gt: Some(SerdeF64(0.0)),
                }))
                .await?
                .pool_shares;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_positions.last().unwrap().id.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                let id: Bytes = subgraph_position.user.id.0.into();

                let tokenized_vault_id = if tokenized_vault_positions.contains_key(&id) {
                    Some(id.clone())
                } else {
                    None
                };

                positions.push(BaseWeightedPosition::new_non_negative(
                    id,
                    subgraph_position.user.id.0,
                    dehumanize_u256(subgraph_position.balance.0, 18).with_context(|| {
                        format!(
                            "Could not scale up with 18 dercimals pool shares position balance {}",
                            subgraph_position.balance.0
                        )
                    })?,
                    tokenized_vault_id,
                ));
            }

            if last_id.inner().is_empty() {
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
        anyhow::bail!("Balancer v3 does not support real-time events processing")
    }
}
