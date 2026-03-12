use std::collections::HashMap;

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
        positions::{BaseWeightedPosition, BaseWeightedPositions, TokenizedVaultPosition},
        serde::{SerdeF64, SerdeU256},
    },
    utils::dehumanize_u256,
};

use crate::{
    gql::{
        PAGE_SIZE, lithos_amm_subgraph_schema as schema,
        utils::{cynic_id_to_address, cynic_id_to_bytes},
    },
    traits::{
        BaseUpdateEvent, Update,
        amm::full_range_liquidity::{
            FullRangeLiquidityAmmPool, FullRangeLiquidityProcessableAmmDataSource,
            TokenAddressWithTvl,
        },
    },
};

use super::LithosSubgraphClient;

// pair information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "Token")]
struct Token {
    id: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "Pair")]
struct PairInformation {
    token0: Token,
    token1: Token,
    reserve0: SerdeF64,
    reserve1: SerdeF64,
    total_supply: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct PairInformationAtBlockVariables {
    pair: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "lithos-amm-subgraph",
    graphql_type = "Query",
    variables = "PairInformationAtBlockVariables"
)]
struct PairInformationAtBlockQuery {
    #[arguments(id: $pair, block: { number: $block })]
    pair: Option<PairInformation>,
}

// initial campaign positions query struct (standard and gauges)

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "User")]
struct WrappedUser {
    id: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "LiquidityPosition")]
struct LiquidityPositionAtBlock {
    id: cynic::Id,
    user: WrappedUser,
    liquidity_token_balance: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct LiquidityPositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    pair: String,
    balance_gt: Option<SerdeF64>,
    last_id: Option<cynic::Id>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "lithos-amm-subgraph",
    graphql_type = "Query",
    variables = "LiquidityPositionsAtBlockVariables"
)]
struct LiquidityPositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pair: $pair, id_gt: $last_id, liquidityTokenBalance_gt: $balance_gt }
    )]
    liquidity_positions: Vec<LiquidityPositionAtBlock>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "Gauge")]
struct WrappedGauge {
    id: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "GaugePosition")]
struct GaugePositionAtBlock {
    id: cynic::Id,
    gauge: WrappedGauge,
    user: WrappedUser,
    staked_balance: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct GaugePositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    pair: String,
    balance_gt: Option<SerdeU256>,
    last_id: Option<cynic::Id>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "lithos-amm-subgraph",
    graphql_type = "Query",
    variables = "GaugePositionsAtBlockVariables"
)]
struct GaugePositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { gauge_: { pair: $pair }, id_gt: $last_id, stakedBalance_gt: $balance_gt }
    )]
    gauge_positions: Vec<GaugePositionAtBlock>,
}

#[async_trait::async_trait]
impl FullRangeLiquidityProcessableAmmDataSource for LithosSubgraphClient {
    async fn fetch_full_range_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<FullRangeLiquidityAmmPool> {
        let PairInformation {
            token0,
            token1,
            reserve0,
            reserve1,
            total_supply,
        } = self
            .client
            .query(PairInformationAtBlockQuery::build(
                PairInformationAtBlockVariables {
                    pair: pool_id.encode_hex_with_prefix().into(),
                    block: block_number as i32,
                },
            ))
            .await?
            .pair
            .with_context(|| {
                format!("No pool with id {pool_id} on Lithos at block number {block_number}")
            })?;

        Ok(FullRangeLiquidityAmmPool {
            liquidity: dehumanize_u256(total_supply.0, 18).with_context(|| {
                format!(
                    "Could not scale total shares {} with 18 decimals",
                    total_supply.0
                )
            })?,
            tokens: vec![
                TokenAddressWithTvl {
                    address: cynic_id_to_address(token0.id)?,
                    tvl: reserve0.0,
                },
                TokenAddressWithTvl {
                    address: cynic_id_to_address(token1.id)?,
                    tvl: reserve1.0,
                },
            ],
        })
    }

    async fn fetch_full_range_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id: cynic::Id = "".into();

        let mut gauge_positions: HashMap<Bytes, Vec<TokenizedVaultPosition>> = HashMap::new();
        loop {
            let subgraph_positions = self
                .client
                .query(GaugePositionsAtBlockQuery::build(
                    GaugePositionsAtBlockVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pair: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.clone()),
                        balance_gt: Some(SerdeU256(U256::ZERO)),
                    },
                ))
                .await?
                .gauge_positions;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_positions.last().unwrap().id.clone()
            };

            for gauge_position in subgraph_positions {
                let id = cynic_id_to_bytes(gauge_position.gauge.id)?;

                gauge_positions
                    .entry(id.clone())
                    .or_default()
                    .push(TokenizedVaultPosition {
                        owner: cynic_id_to_address(gauge_position.user.id)?,
                        shares: gauge_position.staked_balance.0,
                        vault_id: id,
                    });
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        let mut positions = BaseWeightedPositions::default();
        loop {
            let subgraph_positions = self
                .client
                .query(LiquidityPositionsAtBlockQuery::build(
                    LiquidityPositionsAtBlockVariables {
                        block: block_number as i32,
                        page_size: PAGE_SIZE as i32,
                        pair: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.clone()),
                        balance_gt: Some(SerdeF64(0.0)),
                    },
                ))
                .await?
                .liquidity_positions;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_positions.last().unwrap().id.clone()
            };

            for subgraph_position in subgraph_positions {
                let id = cynic_id_to_bytes(subgraph_position.user.id.clone())?;

                let tokenized_vault_id = if gauge_positions.contains_key(&id) {
                    Some(id.clone())
                } else {
                    None
                };

                positions.insert_base_position(BaseWeightedPosition::new_non_negative(
                    id,
                    cynic_id_to_address(subgraph_position.user.id)?,
                    dehumanize_u256(subgraph_position.liquidity_token_balance.0, 18).with_context(|| {
                        format!(
                            "Could not scale up with 18 dercimals pool shares position balance {}",
                            subgraph_position.liquidity_token_balance.0
                        )
                    })?,
                    tokenized_vault_id,
                ));
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        for gauge_positions in gauge_positions.into_values() {
            for gauge_position in gauge_positions {
                positions.insert_tokenized_vault_position(gauge_position)?;
            }
        }

        Ok(positions)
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
        anyhow::bail!("Lithos does not support real-time events processing")
    }
}

// #[cfg(test)]
// mod test {
//     use super::*;

//     #[tokio::test]
//     async fn test_fetch_positions() {
//         let client = LithosSubgraphClient::new("https://api.goldsky.com/api/public/project_cmfuu39qbys1j01009omjbmts/subgraphs/lithos-subgraph-mainnet/v1.0.15/gn".into()).unwrap();
//         client
//             .fetch_full_range_positions_at_block(
//                 8348667,
//                 "0x4388dca346165fdc6cbc9e1e388779c66c026d27"
//                     .parse()
//                     .unwrap(),
//             )
//             .await
//             .unwrap();
//     }
// }
