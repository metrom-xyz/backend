use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{B256, U256},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        serde::{SerdeAddress, SerdeAmmPoolId, SerdeB256, SerdeU256},
    },
    utils::humanize_u256,
};

use crate::{
    gql::{PAGE_SIZE, carbon_amm_subgraph_schema as schema},
    traits::amm::{BaseTokenAmmDataSource, PriceableAmmPool, TokenWithTvl},
};

use super::CarbonBaseTokenSubgraphClient;

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeB256,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    liquidity: SerdeU256,
}

// priceable pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeB256>,
    addresses: Option<Vec<SerdeAmmPoolId>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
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
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Order")]
pub struct SubgraphLiquidityOrder {
    pub liquidity: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Strategy")]
pub struct SubgraphLiquidityStrategy {
    pub id: SerdeB256,
    pub owner: SerdeAddress,
    pub order0: SubgraphLiquidityOrder,
    pub order1: SubgraphLiquidityOrder,
}

#[derive(QueryVariables, Debug)]
struct LiquidityByOwnersQueryVariables {
    page_size: Option<i32>,
    pool: Option<String>,
    active: Option<bool>,
    last_id: Option<SerdeB256>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
    graphql_type = "Query",
    variables = "LiquidityByOwnersQueryVariables"
)]
struct LiquidityByOwnersQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, pool: $pool, active: $active, owner_in: $addresses }
    )]
    strategies: Vec<SubgraphLiquidityStrategy>,
}

#[async_trait::async_trait]
impl BaseTokenAmmDataSource for CarbonBaseTokenSubgraphClient {
    async fn fetch_priceable_pools_by_ids(
        &self,
        base_token_addresses: &[Address],
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = HashMap::new();
        let mut last_id = B256::ZERO;

        let ids: Vec<SerdeAmmPoolId> = ids.into_iter().map(|id| id.into()).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_id: Some(SerdeB256(last_id)),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < PAGE_SIZE {
                B256::ZERO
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

            if last_id == B256::ZERO {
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
        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();

        let mut last_id = B256::ZERO;

        loop {
            let strategies = self
                .client
                .query(LiquidityByOwnersQuery::build(
                    LiquidityByOwnersQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        pool: Some(pool.clone()),
                        active: Some(true),
                        last_id: Some(last_id.into()),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?
                .strategies;

            last_id = if strategies.len() < PAGE_SIZE {
                B256::ZERO
            } else {
                strategies.last().unwrap().id.0
            };

            for strategy in strategies.into_iter() {
                *liquidity.entry(strategy.owner.0).or_default() +=
                    strategy.order0.liquidity.0 + strategy.order1.liquidity.0;
            }

            if last_id == B256::ZERO {
                break;
            }
        }

        Ok(liquidity)
    }
}

fn convert_subgraph_token(token: SubgraphToken, tvl: U256) -> anyhow::Result<TokenWithTvl> {
    Ok(TokenWithTvl {
        address: token.id.0,
        decimals: token.decimals,
        name: token.name,
        symbol: token.symbol,
        tvl: humanize_u256(tvl, token.decimals as u8)?,
    })
}

fn convert_priceable_amm_pool_containing_base_tokens(
    pool: SubgraphPriceableAmmPool,
    dex: String,
    base_tokens: &[Address],
) -> anyhow::Result<Option<PriceableAmmPool<TokenWithTvl>>> {
    if !base_tokens.contains(&pool.token0.id.0) || !base_tokens.contains(&pool.token1.id.0) {
        return Ok(None);
    }

    Ok(Some(PriceableAmmPool {
        dex,
        amm: Amm::Carbon,
        liquidity_type: AmmPoolLiquidityType::Concentrated,
        liquidity: pool.liquidity.0,
        id: pool.id.0.into(),
        tokens: vec![
            convert_subgraph_token(pool.token0, pool.token0_tvl.0)?,
            // notice the price is inverted here because it represents the amount of token
            // 1 required to get 1 unit of token 0. We actually want the opposite, so we invert
            convert_subgraph_token(pool.token1, pool.token1_tvl.0)?,
        ],
        // TODO: add fee here
        fee: None,
    }))
}
