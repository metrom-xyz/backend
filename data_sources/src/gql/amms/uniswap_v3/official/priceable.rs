use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{I256, U256},
};
use anyhow::Context;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::types::{
    address::Address,
    amm::Amm,
    amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType,
    serde::{SerdeAddress, SerdeF64, SerdeI256, SerdeU256},
};

use crate::{
    gql::{
        PAGE_SIZE, uniswap_v3_amm_official_subgraph_schema as schema, utils::subgraph_fee_to_f64,
    },
    traits::amm::{PriceableAmmDataSource, PriceableAmmPool, PriceableToken},
};

use super::UniswapV3OfficialPriceableSubgraphClient;

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-official-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: cynic::Id,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-official-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: cynic::Id,
    token0: SubgraphToken,
    token1: SubgraphToken,
    volume_token0: SerdeF64,
    volume_token1: SerdeF64,
    total_value_locked_token0: SerdeF64,
    total_value_locked_token1: SerdeF64,
    token_0_price: SerdeF64,
    liquidity: SerdeU256,
    fee_tier: SerdeU256,
}

// priceable pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<cynic::Id>,
    addresses: Option<Vec<cynic::Id>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-official-subgraph",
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
    last_token0_pools_id: Option<cynic::Id>,
    last_token1_pools_id: Option<cynic::Id>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-official-subgraph",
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
    last_token0_pool_id: Option<cynic::Id>,
    last_token1_pool_id: Option<cynic::Id>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-official-subgraph",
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
#[cynic(schema = "uniswap-v3-amm-official-subgraph", graphql_type = "Pool")]
pub struct WrappedPoolTick {
    pub tick: Option<SerdeI256>,
}

#[derive(QueryVariables, Debug)]
struct PoolTickQueryVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-official-subgraph",
    graphql_type = "Query",
    variables = "PoolTickQueryVariables"
)]
struct PoolTickQuery {
    #[arguments(id: $pool)]
    pool: Option<WrappedPoolTick>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-official-subgraph", graphql_type = "Position")]
pub struct SubgraphLiquidityPosition {
    pub id: cynic::Id,
    pub owner: SerdeAddress,
    pub liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct LiquidityByOwnersQueryVariables {
    page_size: Option<i32>,
    pool: Option<String>,
    last_id: Option<cynic::Id>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<SerdeAddress>>,
    tick: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-official-subgraph",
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
            tickLower_: { tickIdx_lte: $tick },
            tickUpper_: { tickIdx_gte: $tick }
        }
    )]
    positions: Vec<SubgraphLiquidityPosition>,
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for UniswapV3OfficialPriceableSubgraphClient {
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
        let mut last_id: cynic::Id = "".into();

        let ids: Vec<cynic::Id> = ids
            .into_iter()
            .map(|id| id.encode_hex_with_prefix().into())
            .collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_id: Some(last_id.clone()),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_pools.last().unwrap().id.clone()
            };

            for pool in subgraph_pools.into_iter() {
                let address: AmmPoolId =
                    pool.id.inner().parse().with_context(|| {
                        format!("Could not parse pool address {}", pool.id.inner())
                    })?;
                pools.insert(
                    address,
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            if last_id.inner().is_empty() {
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
        let mut last_token0_pools_id: cynic::Id = "".into();
        let mut last_token1_pools_id: cynic::Id = "".into();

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
                        last_token0_pools_id: Some(last_token0_pools_id.clone()),
                        last_token1_pools_id: Some(last_token1_pools_id.clone()),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pools_id = last.id.clone();
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pools_id = last.id.clone();
            }

            let should_break =
                response.token0_pools.len() < PAGE_SIZE && response.token1_pools.len() < PAGE_SIZE;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                let address: AmmPoolId =
                    pool.id.inner().parse().with_context(|| {
                        format!("Could not parse pool address {}", pool.id.inner())
                    })?;
                priceable_pools.insert(
                    address,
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
        let mut last_token0_pool_id: cynic::Id = "".into();
        let mut last_token1_pool_id: cynic::Id = "".into();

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
                        last_token0_pool_id: Some(last_token0_pool_id.clone()),
                        last_token1_pool_id: Some(last_token1_pool_id.clone()),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pool_id = last.id.clone();
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pool_id = last.id.clone();
            }

            let should_break =
                response.token0_pools.len() < PAGE_SIZE && response.token1_pools.len() < PAGE_SIZE;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                let address: AmmPoolId =
                    pool.id.inner().parse().with_context(|| {
                        format!("Could not parse pool address {}", pool.id.inner())
                    })?;
                priceable_pools.insert(
                    address,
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

        let mut last_id: cynic::Id = "".into();

        let tick: SerdeI256 = self
            .client
            .query(PoolTickQuery::build(PoolTickQueryVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool
            .with_context(|| format!("No pool with id {pool_id}"))?
            .tick
            .unwrap_or(SerdeI256(I256::ZERO))
            .0
            .into();

        loop {
            let positions = self
                .client
                .query(LiquidityByOwnersQuery::build(
                    LiquidityByOwnersQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        pool: Some(pool.clone()),
                        liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.clone()),
                        addresses: Some(addresses.clone()),
                        tick: Some(tick),
                    },
                ))
                .await?
                .positions;

            last_id = if positions.len() < PAGE_SIZE {
                "".into()
            } else {
                positions.last().unwrap().id.clone()
            };

            for position in positions.into_iter() {
                *liquidity.entry(position.owner.0).or_default() += position.liquidity.0;
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        Ok(liquidity)
    }
}

fn convert_subgraph_token(
    token: SubgraphToken,
    tvl: f64,
    volume: f64,
    fee: Option<f64>,
    token0_price: f64,
) -> anyhow::Result<PriceableToken> {
    let address: Address = token
        .id
        .inner()
        .parse()
        .with_context(|| format!("Could not parse token address {}", token.id.inner()))?;

    let decimals: i32 = token.decimals.0.try_into().with_context(|| {
        format!(
            "Could not convert token decimals {} to i32",
            token.decimals.0
        )
    })?;

    let tvl = if let Some(fee) = fee {
        // this adjustment comes from the fact that the official subgraph
        // is counting fees as part of the pool's overall TVL
        tvl - (volume * fee / 100.0 / 2.0)
    } else {
        tvl
    };

    Ok(PriceableToken {
        address,
        decimals,
        name: token.name,
        symbol: token.symbol,
        tvl,
        token0_price,
    })
}

fn convert_priceable_amm_pool(
    pool: SubgraphPriceableAmmPool,
    dex: String,
    fee_unit: Option<u32>,
) -> anyhow::Result<PriceableAmmPool<PriceableToken>> {
    let id: AmmPoolId = pool
        .id
        .inner()
        .parse()
        .with_context(|| format!("Could not parse pool address {}", pool.id.inner()))?;

    let fee_tier: i32 = pool
        .fee_tier
        .0
        .try_into()
        .with_context(|| format!("Could not parse fee tier {} to i32", pool.fee_tier.0))?;

    let fee = subgraph_fee_to_f64(fee_tier, fee_unit);

    Ok(PriceableAmmPool {
        dex,
        amm: Amm::UniswapV3,
        liquidity_type: AmmPoolLiquidityType::Concentrated,
        liquidity: pool.liquidity.0,
        id,
        tokens: vec![
            convert_subgraph_token(
                pool.token0,
                pool.total_value_locked_token0.0,
                pool.volume_token0.0,
                fee,
                1.0,
            )?,
            convert_subgraph_token(
                pool.token1,
                pool.total_value_locked_token1.0,
                pool.volume_token1.0,
                fee,
                pool.token_0_price.0,
            )?,
        ],
        fee,
    })
}
