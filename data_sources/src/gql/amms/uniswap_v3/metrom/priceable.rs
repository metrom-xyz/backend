use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        serde::{SerdeAddress, SerdeAmmPoolId, SerdeBytes, SerdeF64, SerdeU256},
    },
    utils::humanize_u256,
};

use crate::{
    gql::{PAGE_SIZE, uniswap_v3_amm_metrom_subgraph_schema as schema, utils::subgraph_fee_to_f64},
    traits::amm::{PriceableAmmDataSource, PriceableAmmPool, PriceableToken},
};

use super::UniswapV3MetromPriceableSubgraphClient;

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-metrom-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    liquidity: SerdeU256,
    price: SerdeF64,
    fee: i32,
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
    schema = "uniswap-v3-amm-metrom-subgraph",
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

// priceable pools by tokens query

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pools_id: Option<SerdeAddress>,
    last_token1_pools_id: Option<SerdeAddress>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-metrom-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByTokensQueryVariables"
)]
struct PriceableAmmPoolsByTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_token0_pools_id,
            token0_in: $base_token_addresses,
            token1_in: $quote_token_addresses
        }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_token1_pools_id,
            token0_in: $quote_token_addresses,
            token1_in: $base_token_addresses
        }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<SubgraphPriceableAmmPool>,
}

// all priceable pools query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsContainingTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pool_id: Option<SerdeAddress>,
    last_token1_pool_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-metrom-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsContainingTokensQueryVariables"
)]
struct PriceableAmmPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token0_pool_id, liquidity_gt: $liquidity_gt, token0_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token1_pool_id, liquidity_gt: $liquidity_gt, token1_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<SubgraphPriceableAmmPool>,
}

// liquidity by owners query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-metrom-subgraph", graphql_type = "Pool")]
pub struct WrappedPoolTick {
    pub tick: i32,
}

#[derive(QueryVariables, Debug)]
struct PoolTickQueryVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-metrom-subgraph",
    graphql_type = "Query",
    variables = "PoolTickQueryVariables"
)]
struct PoolTickQuery {
    #[arguments(id: $pool)]
    pool: Option<WrappedPoolTick>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-metrom-subgraph", graphql_type = "Position")]
pub struct SubgraphLiquidityPosition {
    pub id: SerdeBytes,
    pub owner: SerdeAddress,
    pub liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct LiquidityByOwnersQueryVariables {
    page_size: Option<i32>,
    pool: Option<String>,
    last_id: Option<SerdeBytes>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<SerdeAddress>>,
    tick: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-metrom-subgraph",
    graphql_type = "Query",
    variables = "LiquidityByOwnersQueryVariables"
)]
struct LiquidityByOwnersQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            pool: $pool,
            liquidity_gt: $liquidity_gt,
            owner_in: $addresses,
            lowerTick_lte: $tick,
            upperTick_gte: $tick
        }
    )]
    positions: Vec<SubgraphLiquidityPosition>,
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for UniswapV3MetromPriceableSubgraphClient {
    fn supports_get_all_pools_with_tvl(&self) -> bool {
        self.supports_get_all_pools_with_tvl
    }

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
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
                pools.insert(
                    pool.id.0.into(),
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            if last_id == Address::ZERO_B160 {
                break;
            }
        }

        Ok(pools)
    }

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if base_token_addresses.is_empty() || quote_token_addresses.is_empty() {
            return Ok(HashMap::new());
        }

        if let Some(ref pool_id_algorithm) = self.pool_id_algorithm {
            return self
                .fetch_priceable_pools_by_ids(
                    pool_id_algorithm
                        .amm_pool_ids_by_tokens(base_token_addresses, quote_token_addresses)?,
                )
                .await;
        }

        let mut priceable_pools = HashMap::new();
        let mut last_token0_pools_id = Address::ZERO_B160;
        let mut last_token1_pools_id = Address::ZERO_B160;

        let base_token_addresses: Vec<String> = base_token_addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        let quote_token_addresses: Vec<String> = quote_token_addresses
            .iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let response = self
                .client
                .query(PriceableAmmPoolsByTokensQuery::build(
                    PriceableAmmPoolsByTokensQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_token0_pools_id: Some(SerdeAddress(last_token0_pools_id)),
                        last_token1_pools_id: Some(SerdeAddress(last_token1_pools_id)),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pools_id = last.id.0;
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pools_id = last.id.0;
            }

            let should_break =
                response.token0_pools.len() < PAGE_SIZE && response.token1_pools.len() < PAGE_SIZE;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                priceable_pools.insert(
                    pool.id.0.into(),
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            if should_break {
                break;
            }
        }

        Ok(priceable_pools)
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        if !self.supports_get_all_pools_with_tvl {
            Err(anyhow::anyhow!(
                "Fetching all pools with TVLs is not supported"
            ))?;
        }

        let mut priceable_pools = HashMap::new();
        let mut last_token0_pool_id = Address::ZERO_B160;
        let mut last_token1_pool_id = Address::ZERO_B160;

        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let response = self
                .client
                .query(PriceableAmmPoolsContainingTokensQuery::build(
                    PriceableAmmPoolsContainingTokensQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_token0_pool_id: Some(SerdeAddress(last_token0_pool_id)),
                        last_token1_pool_id: Some(SerdeAddress(last_token1_pool_id)),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pool_id = last.id.0;
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pool_id = last.id.0;
            }

            let should_break =
                response.token0_pools.len() < PAGE_SIZE && response.token1_pools.len() < PAGE_SIZE;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                priceable_pools.insert(
                    pool.id.0.into(),
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            if should_break {
                break;
            }
        }

        Ok(priceable_pools)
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

        let mut last_id = Bytes::new();

        let tick = self
            .client
            .query(PoolTickQuery::build(PoolTickQueryVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool
            .with_context(|| format!("No pool with id {pool_id}"))?
            .tick;

        loop {
            let positions = self
                .client
                .query(LiquidityByOwnersQuery::build(
                    LiquidityByOwnersQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        pool: Some(pool.clone()),
                        liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
                        addresses: Some(addresses.clone()),
                        tick: Some(tick),
                    },
                ))
                .await?
                .positions;

            last_id = if positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                positions.last().unwrap().id.0.clone()
            };

            for position in positions.into_iter() {
                *liquidity.entry(position.owner.0).or_default() += position.liquidity.0;
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(liquidity)
    }
}

fn convert_subgraph_token(
    token: SubgraphToken,
    tvl: U256,
    token0_price: f64,
) -> anyhow::Result<PriceableToken> {
    Ok(PriceableToken {
        address: token.id.0,
        decimals: token.decimals,
        name: token.name,
        symbol: token.symbol,
        tvl: humanize_u256(tvl, token.decimals as u8)?,
        token0_price,
    })
}

fn convert_priceable_amm_pool(
    pool: SubgraphPriceableAmmPool,
    dex: String,
    fee_unit: Option<u32>,
) -> anyhow::Result<PriceableAmmPool<PriceableToken>> {
    Ok(PriceableAmmPool {
        dex,
        amm: Amm::UniswapV3,
        liquidity_type: AmmPoolLiquidityType::Concentrated,
        liquidity: pool.liquidity.0,
        id: pool.id.0.into(),
        tokens: vec![
            convert_subgraph_token(pool.token0, pool.token0_tvl.0, 1.0)?,
            // notice the price is inverted here because it represents the amount of token
            // 1 required to get 1 unit of token 0. We actually want the opposite, so we invert
            convert_subgraph_token(pool.token1, pool.token1_tvl.0, 1.0 / pool.price.0)?,
        ],
        fee: subgraph_fee_to_f64(pool.fee, fee_unit),
    })
}
