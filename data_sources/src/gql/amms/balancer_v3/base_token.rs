use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use std::collections::HashMap;

use metrom_commons::{
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        serde::{SerdeAddress, SerdeAmmPoolId, SerdeF64},
    },
    utils::dehumanize_u256,
};

use crate::{
    gql::{
        PAGE_SIZE, amms::balancer_v3::BalancerV3BaseTokenSubgraphClient,
        balancer_v3_pools_amm_subgraph_schema as schema,
    },
    traits::amm::{BaseTokenAmmDataSource, PriceableAmmPool, TokenWithTvl},
};

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "PoolToken")]
pub struct SubgraphToken {
    pub address: SerdeAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub balance: SerdeF64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeAddress,
    tokens: Vec<SubgraphToken>,
    total_shares: SerdeF64,
}

// priceable pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAmmPoolId>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "balancer-v3-pools-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByAddressesQueryVariables"
)]
struct PriceableAmmPoolsByAddressesQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, id_in: $addresses }
    )]
    pools: Vec<SubgraphPriceableAmmPool>,
}

// liquidity by owners query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "User")]
pub struct WrappedUser {
    id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "balancer-v3-pools-amm-subgraph", graphql_type = "PoolShare")]
pub struct SubgraphPoolShare {
    pub id: cynic::Id,
    pub user: WrappedUser,
    pub balance: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct LiquidityByOwnersQueryVariables {
    page_size: Option<i32>,
    pool: Option<String>,
    last_id: Option<cynic::Id>,
    balance_gt: Option<SerdeF64>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "balancer-v3-pools-amm-subgraph",
    graphql_type = "Query",
    variables = "LiquidityByOwnersQueryVariables"
)]
struct LiquidityByOwnersQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, pool: $pool, balance_gt: $balance_gt, user_in: $addresses }
    )]
    pool_shares: Vec<SubgraphPoolShare>,
}

#[async_trait::async_trait]
impl BaseTokenAmmDataSource for BalancerV3BaseTokenSubgraphClient {
    async fn fetch_priceable_pools_by_ids(
        &self,
        base_token_addresses: &[Address],
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO_B160;
        let ids: Vec<SerdeAmmPoolId> = ids.into_iter().map(|id| id.into()).collect();

        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < PAGE_SIZE {
                Address::ZERO_B160
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                if let Some(pool) = convert_priceable_amm_pool_containing_base_tokens(
                    pool,
                    self.dex.clone(),
                    base_token_addresses,
                )? {
                    pools.insert(pool.id, pool);
                }
            }

            if last_id == Address::ZERO_B160 {
                break;
            }
        }

        Ok(pools)
    }

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let mut liquidity = HashMap::new();

        if addresses.is_empty() {
            return Ok(liquidity);
        }

        let pool = pool_id.encode_hex_with_prefix();
        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        let mut last_id: cynic::Id = "".into();

        loop {
            let positions = self
                .client
                .query(LiquidityByOwnersQuery::build(
                    LiquidityByOwnersQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        pool: Some(pool.clone()),
                        balance_gt: Some(SerdeF64(0.0)),
                        last_id: Some(last_id.clone()),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?
                .pool_shares;

            last_id = if positions.len() < PAGE_SIZE {
                "".into()
            } else {
                positions.last().unwrap().id.clone()
            };

            for position in positions.into_iter() {
                *liquidity.entry(position.user.id.0).or_default() +=
                    dehumanize_u256(position.balance.0, 18).with_context(|| {
                        format!(
                            "Could not dehumanize position balance {} with 18 decimals",
                            position.balance.0
                        )
                    })?;
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        Ok(liquidity)
    }
}

fn convert_priceable_amm_pool_containing_base_tokens(
    pool: SubgraphPriceableAmmPool,
    dex: String,
    base_tokens: &[Address],
) -> anyhow::Result<Option<PriceableAmmPool<TokenWithTvl>>> {
    let mut tokens = vec![];

    for token in pool.tokens.into_iter() {
        if !base_tokens.contains(&token.address.0) {
            return Ok(None);
        }

        tokens.push(TokenWithTvl {
            address: token.address.0,
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
            tvl: token.balance.0,
        });
    }

    Ok(Some(PriceableAmmPool {
        dex,
        amm: Amm::BalancerV3,
        liquidity_type: AmmPoolLiquidityType::FullRange,
        liquidity: dehumanize_u256(pool.total_shares.0, 18).with_context(|| {
            format!(
                "Could not dehumanize total shares {} with 18 decimals",
                pool.total_shares.0
            )
        })?,
        id: pool.id.0.into(),
        tokens,
        fee: None,
    }))
}
